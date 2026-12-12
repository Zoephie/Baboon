//! Movement controllers, read and run: physics, the collider, flocks and turbulence.

use crate::app::model_preview::load::TagReader;
use super::property::{ParticleProperty, ParticleState};
use super::rules::{GRAVITY, movement_parameter, movement_parameter_or};
use super::seeds::SeedAllocator;
use super::sim::Particle;
use super::{
    Image, SamplerKind, TextureImage, clamped_unit, decode_image, dot, has_flag, minus,
};
use blam_tags::TagStruct;

/// What a collider's particles meet besides the preview's ground: a level's
/// structure and instanced geometry, cast as the game casts
/// (`update_particles_collider`'s `collision_test_vector`), all in the
/// particles' field.
pub(in crate::app::model_preview) trait ParticleSurface: Send + Sync + std::fmt::Debug {
    /// The first surface the step from `from` along `step` (the whole
    /// segment) meets: the point, the surface's unit normal, both in the
    /// field, and the normal's world `z` (`at rest` above 0.8).
    fn first_hit(&self, from: [f32; 3], step: [f32; 3]) -> Option<SurfaceHit>;

    /// [`Self::first_hit`] for a ray of Halo 4 Havok layer `layer`
    /// (`PhysicsRayCast`); a surface without Havok layers casts as
    /// [`Self::first_hit`].
    fn first_hit_on_layer(&self, from: [f32; 3], step: [f32; 3], layer: u8) -> Option<SurfaceHit> {
        let _ = layer;
        self.first_hit(from, step)
    }

    /// The first thing a collider of `structure` and `media` meets
    /// (`update_particles_collider`'s flags), and whether it is water (a
    /// `_collision_result_media` hit). The structure is tested first; water
    /// only where it meets none (halo3.dll `collision_test_vector`, the
    /// `water_physics_test_vector` call at 0x1801FDF18, skipped once a
    /// structure or instance hit is found). By default a surface has no
    /// water.
    /// [`Self::first_hit_with`], also meeting placed objects of `objects` (an
    /// `ObjectKinds` bit set, `next::effects::object_collision`), the nearest
    /// kept; a surface without objects ignores them.
    fn first_hit_meeting(&self, from: [f32; 3], step: [f32; 3], structure: bool, media: bool, objects: u32) -> Option<(SurfaceHit, bool)> {
        let _ = objects;
        self.first_hit_with(from, step, structure, media)
    }

    /// The world's wind at `at` (the field's frame) `time` seconds into the
    /// level (Halo 2's `wind_get_velocity`); none by default.
    fn wind(&self, at: [f32; 3], time: f32) -> [f32; 3] {
        let _ = (at, time);
        [0.0; 3]
    }

    fn first_hit_with(&self, from: [f32; 3], step: [f32; 3], structure: bool, media: bool) -> Option<(SurfaceHit, bool)> {
        let _ = media;
        if structure { self.first_hit(from, step).map(|hit| (hit, false)) } else { None }
    }

    /// The level view's collision heap its budgeted colliders score into
    /// (Reach, Halo 4: [`super::collision_heap`]), the heap's camera in the
    /// field's space, and the field's key; none without one.
    fn collision_budget(&self) -> Option<CollisionBudget<'_>> {
        None
    }
}

/// [`ParticleSurface::collision_budget`]'s answer.
pub(in crate::app::model_preview) struct CollisionBudget<'a> {
    pub(in crate::app::model_preview) heap: &'a super::collision_heap::CollisionHeap,
    pub(in crate::app::model_preview) camera: super::collision_heap::HeapCamera,
    pub(in crate::app::model_preview) field: u64,
}

/// Where a step met a [`ParticleSurface`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct SurfaceHit {
    pub(in crate::app::model_preview) point: [f32; 3],
    pub(in crate::app::model_preview) normal: [f32; 3],
    pub(in crate::app::model_preview) world_up: f32,
}

/// What a collider collides with: the preview's ground plane (along `up`,
/// `height` below its frame's origin), or a surface.
#[derive(Clone, Copy)]
pub(super) enum Contact<'a> {
    Plane([f32; 3], f32),
    Surface(&'a dyn ParticleSurface),
}

/// `update_particles_collider`'s at-rest test: a surface whose normal's world
/// `z` passes this holds a particle up (halo3.dll 0x180270AF8, the
/// `dword_180846E00` compare).
pub(super) const AT_REST_NORMAL_Z: f32 = 0.8;

/// A swarm's `update_particles_flocking` parameters: separation, cohesion and
/// alignment (0 to 4), then the speed and acceleration limits (6 to 8).
#[derive(Debug)]
pub(in crate::app::model_preview) struct ParticleFlock {
    separation_distance: ParticleProperty,
    separation_weight: ParticleProperty,
    cohesion_distance: ParticleProperty,
    cohesion_weight: ParticleProperty,
    alignment_weight: ParticleProperty,
    minimum_velocity: ParticleProperty,
    maximum_velocity: ParticleProperty,
    maximum_acceleration: ParticleProperty,
    /// Halo 2's parameter 5 (H2-FX-AUDIT): how far ahead along its velocity a
    /// particle looks for the world; none for Halo 3's (not ported there).
    avoidance: Option<ParticleProperty>,
    /// Halo 4: the avoidance's Havok ray layer (27, `physical_projectile`);
    /// none for Halo 2's structure cast.
    avoidance_layer: Option<u8>,
}

/// `update_particles_collider`'s two, against the preview's ground.
#[derive(Debug)]
pub(in crate::app::model_preview) struct ParticleCollider {
    elasticity: ParticleProperty,
    friction: ParticleProperty,
    /// `collide with structure`, and `collide with media` (water).
    structure: bool,
    media: bool,
    /// Halo 2: the placed objects its own flags meet (`ObjectKinds` bits:
    /// `collide with scenery` the scenery type, `vehicles`, `bipeds`;
    /// `sub_53DF20`'s object bits, type `t` at bit `t + 4` in `sub_504E50`).
    objects: u32,
    /// Halo 2's cast (`sub_53DF20`, halo2_tag_test): from a step behind the
    /// particle along twelve steps, a hit counting within the first sixth,
    /// so the segment one step behind to one step ahead. Halo 3's runs from
    /// the particle along its step.
    behind: bool,
    /// Reach's budgeted collider (REACH-FX-AUDIT, [`read_reach_collider`]).
    budget: Option<ReachColliderTerms>,
}

/// What Reach's collider reads past friction and elasticity: its nine
/// parameters as constants (`update_particles_collider` evaluates those
/// constant per instance, the rest read 0) for `get_particle_priority`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct ReachColliderTerms {
    pub(in crate::app::model_preview) params: [f32; 9],
}

/// `c_particle_movement_definition::get_default_value`'s collider table
/// (the 360's 0x852716C8), which `fully_index_parameters_and_postprocess`
/// (0x82EE1570) fills a missing parameter from: friction 0, elasticity 1,
/// priority 1, off-view factor 0, 0.7, near 2, far 10, 0, 2.
const REACH_COLLIDER_DEFAULTS: [f32; 9] = [0.0, 1.0, 1.0, 0.0, 0.7, 2.0, 10.0, 0.0, 2.0];

/// `collide_particle`'s look-ahead in frames: the cast runs five frames of
/// the particle's velocity and gravity, and a hit within the first fifth
/// (this frame) is met.
const REACH_LOOK_AHEAD: f32 = 5.0;

/// A Reach emitter's `collider` movement (REACH-FX-AUDIT): present for any
/// of `collide with structure`, `water`, `scenery`, `vehicles`, `bipeds`
/// (`collide_particle`'s flag build: structure and instances 0x2, water
/// 0x4, objects 0x8/0x10/0x20); its parameters by id with Reach's defaults
/// ([`REACH_COLLIDER_DEFAULTS`]); 5 and 6 forced to constants 0 and 10, the
/// far kept past the near (`fully_index_parameters_and_postprocess`: a
/// property authored forced-constant keeps its value; the kit's tags force
/// none [inferred]).
pub(super) fn read_reach_collider(
    reader: &TagReader,
    emitter: TagStruct<'_>,
    flagged: impl Fn(&str) -> bool,
    seeds: &mut SeedAllocator,
) -> Option<ParticleCollider> {
    let (structure, water) = (flagged("collide with structure"), flagged("collide with water"));
    let objects = ["collide with scenery", "collide with vehicles", "collide with bipeds"].into_iter().any(&flagged);
    let movement = emitter.descend("particle movement").filter(|_| structure || water || objects)?;
    let mut properties = Vec::with_capacity(9);
    for (id, default) in REACH_COLLIDER_DEFAULTS.into_iter().enumerate() {
        properties.push(movement_parameter_or(reader, movement, "collider", id as i128, default, seeds)?);
    }
    // Constant per instance: no state the property reads.
    let mut params: [f32; 9] = std::array::from_fn(|id| {
        let property = &properties[id];
        if property.used_states() == 0 { property.scalar(&ParticleState::default()) } else { 0.0 }
    });
    params[5] = 0.0;
    params[6] = 10.0f32.max(params[5] + 0.000_1);
    let mut properties = properties.into_iter();
    let friction = properties.next()?;
    let elasticity = properties.next()?;
    // `collide_particle`'s objects bits (the 360's 0x82EDE488–0x82EDE4F0):
    // scenery 0x8 → scenery (7), vehicles 0x10 → vehicles (2), bipeds 0x20 →
    // bipeds (1); one type each, Ares' `e_collision_test_objects_flag` order.
    use crate::app::model_preview::next::effects::object_collision::ObjectKinds;
    let objects = [("collide with scenery", ObjectKinds::SCENERY), ("collide with vehicles", ObjectKinds::VEHICLES), ("collide with bipeds", ObjectKinds::BIPEDS)]
        .into_iter()
        .filter(|(flag, _)| flagged(flag))
        .fold(ObjectKinds::NONE, |kinds, (_, kind)| kinds.union(kind))
        .0;
    Some(ParticleCollider { elasticity, friction, structure, media: water, objects, behind: false, budget: Some(ReachColliderTerms { params }) })
}

/// A Halo 3 or ODST emitter's `collider` movement, when it collides with
/// structure (which the preview's ground stands for), media (a level's
/// water) or placed objects (`update_particles_collider`, Ares
/// `particle_movement_definitions.cpp:288`): friction is parameter 0 and
/// elasticity 1. The objects bits are one type each: `collide with
/// scenery` the scenery bit alone (machines and crates have bits of their
/// own the particle never sets), vehicles, bipeds; any of them sets the
/// objects bit, so a collider of objects alone is a collider.
pub(super) fn read_collider(
    reader: &TagReader,
    emitter: TagStruct<'_>,
    flagged: impl Fn(&str) -> bool,
    seeds: &mut SeedAllocator,
) -> Option<ParticleCollider> {
    use crate::app::model_preview::next::effects::object_collision::ObjectKinds;
    let (structure, media) = (flagged("collide with structure"), flagged("collide with media"));
    let objects = halo3_collider_objects(&flagged);
    let movement = emitter.descend("particle movement").filter(|_| structure || media || objects != ObjectKinds::NONE.0)?;
    let friction = movement_parameter(reader, movement, "collider", 0, seeds)?;
    Some(ParticleCollider {
        elasticity: movement_parameter(reader, movement, "collider", 1, seeds)?,
        friction,
        structure,
        media,
        objects,
        behind: false,
        budget: None,
    })
}

/// [`read_collider`]'s objects bits: `ObjectKinds` of the flags set.
pub(super) fn halo3_collider_objects(flagged: impl Fn(&str) -> bool) -> u32 {
    use crate::app::model_preview::next::effects::object_collision::ObjectKinds;
    [("collide with scenery", ObjectKinds::SCENERY), ("collide with vehicles", ObjectKinds::VEHICLES), ("collide with bipeds", ObjectKinds::BIPEDS)]
        .into_iter()
        .filter(|(name, _)| flagged(name))
        .fold(ObjectKinds::NONE, |kinds, (_, kind)| kinds.union(kind))
        .0
}

/// A Halo 2 `particle_physics`' `collider` movement as tool's postprocess
/// leaves it (`sub_6A0E80`, MCC halo2_mcc_tool): present while the tag's own
/// flags name any `collide with`, its parameters from the tag, then its
/// template chain, else 1 (`sub_6A1360`); friction is parameter 0 and
/// elasticity 1, as `sub_53DF20` (halo2_tag_test) reads them, and the cast's
/// structure and media bits are the tag's own `collide with structure` and
/// `collide with media` (`sub_53DF20`'s flag build). Scenery, vehicles and
/// bipeds are objects the level's static collision does not hold.
pub(in crate::app::model_preview) fn read_collider_of(
    reader: &TagReader,
    movement: TagStruct<'_>,
    seeds: &mut SeedAllocator,
) -> Option<ParticleCollider> {
    let flagged = |name: &str| has_flag(movement, "flags", name);
    let collides = ["collide with structure", "collide with media", "collide with scenery", "collide with vehicles", "collide with bipeds"]
        .into_iter()
        .any(flagged);
    if !collides {
        return None;
    }
    let friction = movement_parameter(reader, movement, "collider", 0, seeds)?;
    Some(ParticleCollider {
        elasticity: movement_parameter(reader, movement, "collider", 1, seeds)?,
        friction,
        structure: flagged("collide with structure"),
        media: flagged("collide with media"),
        objects: {
            use crate::app::model_preview::next::effects::object_collision::ObjectKinds;
            let mut kinds = ObjectKinds::NONE;
            for (flag, kind) in [("collide with scenery", ObjectKinds::SCENERY), ("collide with vehicles", ObjectKinds::VEHICLES), ("collide with bipeds", ObjectKinds::BIPEDS)] {
                if flagged(flag) {
                    kinds = kinds.union(kind);
                }
            }
            kinds.0
        },
        behind: true,
        budget: None,
    })
}

/// What a particle does to itself where its step crosses the ground, which
/// runs along `up` and lies `height` below its frame's origin: the part of its
/// velocity into the ground bounces, and the part along it drags.
pub(super) fn bounce(
    position: [f32; 3],
    velocity: [f32; 3],
    (up, height): ([f32; 3], f32),
    dt: f32,
    elasticity: f32,
    friction: f32,
) -> Option<([f32; 3], [f32; 3])> {
    let before = dot(up, position) + height;
    let after = before + dot(up, velocity) * dt;
    if before < 0.0 || after >= 0.0 {
        return None;
    }
    let share = before / (before - after) * dt;
    let keep = 1.0 - friction;
    let into = dot(velocity, up);
    let place =
        std::array::from_fn(|axis| position[axis] + velocity[axis] * share + up[axis] * PUSH_OUT);
    let along: [f32; 3] = std::array::from_fn(|axis| velocity[axis] - up[axis] * into);
    Some((
        place,
        std::array::from_fn(|axis| keep * along[axis] - elasticity * up[axis] * into),
    ))
}

/// `update_particles_collider` on a hit (halo3.dll 0x180270AF8): the
/// velocity split about the surface's normal (`sub_1800A0798`), the part
/// along it kept by `1 - friction` and the part into it turned back by
/// `elasticity`; the particle set at the hit point, pushed out along the
/// normal by [`PUSH_OUT`].
pub(super) fn reflect(hit: SurfaceHit, velocity: [f32; 3], elasticity: f32, friction: f32) -> ([f32; 3], [f32; 3]) {
    let normal = hit.normal;
    let into = dot(velocity, normal);
    let keep = 1.0 - friction;
    let place = std::array::from_fn(|axis| hit.point[axis] + normal[axis] * PUSH_OUT);
    let velocity = std::array::from_fn(|axis| {
        let across = velocity[axis] - normal[axis] * into;
        keep * across - elasticity * normal[axis] * into
    });
    (place, velocity)
}

/// Halo 2's `wind` movement (H2-FX-AUDIT, `sub_53FF00`, halo2_tag_test):
/// parameters 0 (strength), 1 (rate) and 2 (spin), read per particle; the
/// world's wind at the particle (`ParticleSurface::wind`, `wind_get_velocity`
/// through the cluster's weather palette entry) times `(noise(game time +
/// rate · dt) − 0.5) · dt` (`h2::wind::periodic_noise`) times the strength
/// joins its velocity, the same factor times the spin its spin. A particle
/// at rest or ended is left (`flags & 9`, age above 1).
#[derive(Debug)]
pub(in crate::app::model_preview) struct ParticleWind {
    strength: ParticleProperty,
    rate: ParticleProperty,
    spin: ParticleProperty,
    /// Reach's and Halo 4's (REACH-FX-AUDIT, `update_particles_wind`, the
    /// 360's 0x82EE0898): the spin joins the particle's own spin as it is
    /// (`c_particle` +17, turns), not over 360.
    reach: bool,
}

/// `get_default_value`'s wind table (the 360's 0x85271698): strength 1,
/// rate 0, spin 1.
const REACH_WIND_DEFAULTS: [f32; 3] = [1.0, 0.0, 1.0];

/// A Reach or Halo 4 emitter's `wind` movement, when its flags name one
/// (REACH-FX-AUDIT): `update_particles_wind` (the 360's 0x82EE0898) is
/// Halo 2's: `k = (periodic_function_evaluate(10, game time + rate·dt) −
/// 0.5)·dt`, the spin `+= k·spin`, the velocity `+= v·k·strength`. Its `v`
/// is a stack vector the 360 build never writes (`var_260`, read at
/// 0x82EE0D44 and nowhere stored). MCC's `haloreach.dll` (0x18024DF30, the
/// controller switch's case 3 at 0x18024E31C) keeps the same terms and
/// constants, and its `v` is the low dword of a stack slot holding a tag
/// pointer, read as a float into all three components: no wind in either
/// build, only leftover memory. The surface's wind stands in for it, which
/// no Reach level provides (none).
pub(super) fn read_reach_wind(
    reader: &TagReader,
    emitter: TagStruct<'_>,
    flagged: impl Fn(&str) -> bool,
    seeds: &mut SeedAllocator,
) -> Option<ParticleWind> {
    let movement = emitter.descend("particle movement").filter(|_| flagged("wind"))?;
    let mut by_id = |id: usize| movement_parameter_or(reader, movement, "wind", id as i128, REACH_WIND_DEFAULTS[id], seeds);
    Some(ParticleWind { strength: by_id(0)?, rate: by_id(1)?, spin: by_id(2)?, reach: true })
}

/// A Halo 2 `particle_physics`' `wind` movement, when its own flags name one
/// (tool's postprocess, as [`read_h2_flock`]).
pub(in crate::app::model_preview) fn read_h2_wind(
    reader: &TagReader,
    movement: TagStruct<'_>,
    seeds: &mut SeedAllocator,
) -> Option<ParticleWind> {
    if !has_flag(movement, "flags", "wind") {
        return None;
    }
    let mut by_id = |id: i128| movement_parameter(reader, movement, "wind", id, seeds);
    Some(ParticleWind { strength: by_id(0)?, rate: by_id(1)?, spin: by_id(2)?, reach: false })
}

impl ParticleWind {
    /// A wind movement of constant parameters, for a test.
    #[cfg(test)]
    pub(super) fn fixed(strength: f32, rate: f32, spin: f32) -> Self {
        let fixed = |value: f32| ParticleProperty::fixed(value).expect("a constant");
        Self { strength: fixed(strength), rate: fixed(rate), spin: fixed(spin), reach: false }
    }

    /// The same wind as Reach's runs it, for a test.
    #[cfg(test)]
    pub(super) fn as_reach(self) -> Self {
        Self { reach: true, ..self }
    }

    /// `sub_53FF00` over `particles` (module doc of [`ParticleWind`]).
    pub(super) fn update(&self, particles: &mut [Particle], base: ParticleState, dt: f32, world: &dyn ParticleSurface) {
        for particle in particles.iter_mut().filter(|particle| !particle.resting && particle.age <= 1.0) {
            let state = particle.state(base);
            let (strength, rate, spin) = (self.strength.scalar(&state), self.rate.scalar(&state), self.spin.scalar(&state));
            let wind = world.wind(particle.position, base.game_time);
            let k = (crate::app::model_preview::h2::wind::periodic_noise(base.game_time + rate * dt) - 0.5) * dt;
            for axis in 0..3 {
                particle.velocity[axis] += wind[axis] * k * strength;
            }
            // The spin's units are the particle's own (`particle angular
            // velocity`, read in turns: degrees / 360).
            particle.rotation_rate += if self.reach { k * spin } else { k * spin / 360.0 };
        }
    }
}

/// The updates a Halo 2 particle whose cast met nothing skips (`sub_53DF20`:
/// `0xA000`, a count of 5 in flag bits 13-15).
pub(super) const H2_COLLISION_REST: u8 = 5;

/// How far along `along` from `from` the point `at` lies, as a fraction.
fn fraction_along(from: [f32; 3], along: [f32; 3], at: [f32; 3]) -> f32 {
    let length = dot(along, along);
    if length <= 0.0 {
        return 0.0;
    }
    dot(minus(at, from), along) / length
}

/// `update_particles_collider`'s `push_out_distance`.
pub(super) const PUSH_OUT: f32 = 0.005;

/// A Halo 3 or ODST emitter's `swarm` movement, when its flags name one.
pub(super) fn read_flock(
    reader: &TagReader,
    emitter: TagStruct<'_>,
    flagged: impl Fn(&str) -> bool,
    seeds: &mut SeedAllocator,
) -> Option<ParticleFlock> {
    let movement = emitter
        .descend("particle movement")
        .filter(|_| flagged("swarm"))?;
    // Halo 4 (MCC Sapien 0x1406DDF80): parameter 5 is the avoidance, cast on
    // Havok layer 27 unless the movement's `disable swarm collision` (0x800).
    let layer = reader
        .rules()
        .particles
        .swarm_avoidance_layer
        .filter(|_| !flagged("disable swarm collision"));
    let mut by_id = |id: i128| movement_parameter(reader, movement, "swarm", id, seeds);
    let (separation_distance, separation_weight, cohesion_distance, cohesion_weight, alignment_weight) =
        (by_id(0)?, by_id(1)?, by_id(2)?, by_id(3)?, by_id(4)?);
    let avoidance = match layer {
        Some(_) => Some(by_id(5)?),
        None => None,
    };
    Some(ParticleFlock {
        separation_distance,
        separation_weight,
        cohesion_distance,
        cohesion_weight,
        alignment_weight,
        minimum_velocity: by_id(6)?,
        maximum_velocity: by_id(7)?,
        maximum_acceleration: by_id(8)?,
        avoidance,
        avoidance_layer: layer,
    })
}

/// A Halo 2 `particle_physics`' `swarm` movement, when its own flags name
/// one (H2-FX-AUDIT). Tool's postprocess (`sub_6A0E80`, MCC
/// halo2_mcc_tool) keeps a movement only while the tag's own flag asks for
/// it and fills its nine parameters from the tag, then its template chain
/// (`sub_6A1360`), else a constant 1; the game's `sub_53E900`
/// (halo2_tag_test, the third case of `sub_53DE50`) reads parameters 0..4
/// and 6..8 as Halo 3's flocking does: separation from the nearest particle
/// (the first nearest), alignment with it, cohesion toward the location,
/// the change clamped to the most acceleration, eased a quarter, the speed
/// clamped. Parameter 5 is the avoidance: a cast from the particle along its
/// unit velocity times it (`collision_test_vector` with `0x800005`: structure,
/// front faces), whose hit adds the surface's normal to the force (the
/// result's `+40` plane normal).
pub(in crate::app::model_preview) fn read_h2_flock(
    reader: &TagReader,
    movement: TagStruct<'_>,
    seeds: &mut SeedAllocator,
) -> Option<ParticleFlock> {
    if !has_flag(movement, "flags", "swarm") {
        return None;
    }
    let mut by_id = |id: i128| movement_parameter(reader, movement, "swarm", id, seeds);
    Some(ParticleFlock {
        separation_distance: by_id(0)?,
        separation_weight: by_id(1)?,
        cohesion_distance: by_id(2)?,
        cohesion_weight: by_id(3)?,
        alignment_weight: by_id(4)?,
        minimum_velocity: by_id(6)?,
        maximum_velocity: by_id(7)?,
        maximum_acceleration: by_id(8)?,
        avoidance: Some(by_id(5)?),
        avoidance_layer: None,
    })
}

impl ParticleCollider {
    /// A collider of constant `elasticity` and `friction`, for a test.
    #[cfg(test)]
    pub(super) fn fixed(elasticity: f32, friction: f32) -> Self {
        Self {
            elasticity: ParticleProperty::fixed(elasticity).expect("a constant"),
            friction: ParticleProperty::fixed(friction).expect("a constant"),
            structure: true,
            media: false,
            objects: 0,
            behind: false,
            budget: None,
        }
    }

    /// The same collider meeting placed objects of `kinds` (`ObjectKinds`
    /// bits), for a test.
    #[cfg(test)]
    pub(super) fn meeting_objects(self, kinds: u32) -> Self {
        Self { objects: kinds, ..self }
    }

    /// The same collider budgeted as Reach's is (REACH-FX-AUDIT), with
    /// Reach's default parameters, for a test.
    #[cfg(test)]
    pub(super) fn budgeted(self) -> Self {
        let mut params = REACH_COLLIDER_DEFAULTS;
        params[5] = 0.0;
        params[6] = 10.0;
        Self { budget: Some(ReachColliderTerms { params }), ..self }
    }

    /// The same collider casting as Halo 2's does, for a test.
    #[cfg(test)]
    pub(super) fn casting_from_behind(self) -> Self {
        Self { behind: true, ..self }
    }

    /// The same collider meeting `structure` and `media`, for a test.
    #[cfg(test)]
    pub(super) fn meeting(self, structure: bool, media: bool) -> Self {
        Self { structure, media, ..self }
    }

    /// `c_particle_controller::update_particles_collider` (halo3.dll
    /// 0x180270AF8), on the preview's ground or a level's surface.
    pub(super) fn update(
        &self,
        particles: &mut [Particle],
        state: ParticleState,
        contact: Contact<'_>,
        (dies, dies_in_media): (bool, bool),
        hits: &mut Vec<(u64, [f32; 3], [f32; 3])>,
        dt: f32,
    ) {
        for particle in particles.iter_mut().filter(|particle| !particle.resting) {
            let state = particle.state(state);
            let (elasticity, friction) =
                (self.elasticity.scalar(&state), self.friction.scalar(&state));
            let met = match contact {
                // The preview's one surface is level ground, so every hit is
                // one it can stand on. The plane is in the particles' own
                // frame, and for a local system turned off upright its z
                // says nothing about the ground's slope.
                Contact::Plane(..) if !self.structure => None,
                Contact::Plane(up, height) => bounce(
                    particle.position,
                    particle.velocity,
                    (up, height),
                    dt,
                    elasticity,
                    friction,
                )
                .map(|(place, velocity)| (place, velocity, true, false)),
                Contact::Surface(surface) if self.behind => {
                    // Halo 2 (`sub_53DF20`): a particle counting down
                    // (flag bits 13-15) skips this update; the cast runs
                    // from a step behind over twelve steps; a hit within the
                    // first sixth (the step behind to the step ahead) is
                    // met, one farther keeps the particle tested every
                    // update, none rests it five (`0xA000`) and ends its
                    // contact.
                    if particle.collision_countdown > 0 {
                        particle.collision_countdown -= 1;
                        continue;
                    }
                    let step = particle.velocity.map(|axis| axis * dt);
                    let from: [f32; 3] = std::array::from_fn(|axis| particle.position[axis] - step[axis]);
                    let along = step.map(|axis| axis * 12.0);
                    match surface.first_hit_meeting(from, along, self.structure, self.media, self.objects) {
                        None => {
                            particle.collision_countdown = H2_COLLISION_REST;
                            particle.colliding = false;
                            continue;
                        }
                        Some((hit, _)) if fraction_along(from, along, hit.point) >= 1.0 / 6.0 => {
                            particle.collision_countdown = 0;
                            continue;
                        }
                        Some((hit, water)) => {
                            let (place, velocity) = reflect(hit, particle.velocity, elasticity, friction);
                            Some((place, velocity, hit.world_up > AT_REST_NORMAL_Z, water))
                        }
                    }
                }
                Contact::Surface(surface) => {
                    let (from, along) = (particle.position, particle.velocity.map(|axis| axis * dt));
                    // Halo 3: and the placed objects its flags name (CE-FX-AUDIT).
                    surface.first_hit_meeting(from, along, self.structure, self.media, self.objects).map(|(hit, water)| {
                        let (place, velocity) = reflect(hit, particle.velocity, elasticity, friction);
                        (place, velocity, hit.world_up > AT_REST_NORMAL_Z, water)
                    })
                }
            };
            match met {
                Some((place, velocity, standing, water)) => {
                    particle.position = place;
                    particle.velocity = velocity;
                    particle.rotation_rate *= 1.0 - friction;
                    // Whether it came down on something it can stand on
                    // (the game's at-rest bit, 0x10).
                    particle.landed = standing;
                    if !particle.colliding {
                        hits.push((particle.id, place, velocity));
                        particle.colliding = true;
                    }
                    // `dies on structure collision` for structure, `dies in
                    // media` for water.
                    if (dies && !water) || (dies_in_media && water) {
                        particle.age = 1.0;
                    }
                }
                None => particle.colliding = false,
            }
        }
    }
}

impl ParticleCollider {
    /// Reach's and Halo 4's terms, where the collider is budgeted.
    pub(super) fn budget(&self) -> Option<&ReachColliderTerms> {
        self.budget.as_ref()
    }

    /// Reach's and Halo 4's collider (REACH-FX-AUDIT): each particle the
    /// level's heap picked last frame runs `collide_particle` (the 360's
    /// 0x82EDE3B8): a cast of five frames of its velocity, gravity's drop
    /// over them taken off along the world's down (`0.5·g·L·(L − dt)`); a hit
    /// past the first fifth only sets its time to hit, one within it is met
    /// as Halo 3's is (`reflect`, at rest above 0.8, the dies), and none
    /// sets the time to −L. Then each counts its time toward 0 by `dt` and
    /// scores itself into the heap (`update_particles_collider` 0x82EDF348,
    /// [`particle_priority`](super::collision_heap::particle_priority)), keyed
    /// `(field, id)`. `camera` is the heap's, in the field's space.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn update_budgeted(
        &self,
        particles: &mut [Particle],
        state: ParticleState,
        surface: &dyn ParticleSurface,
        (dies, dies_in_media): (bool, bool),
        hits: &mut Vec<(u64, [f32; 3], [f32; 3])>,
        dt: f32,
        (heap, camera, field, down): (&super::collision_heap::CollisionHeap, &super::collision_heap::HeapCamera, u64, [f32; 3]),
    ) {
        let Some(terms) = &self.budget else { return };
        let span = dt * REACH_LOOK_AHEAD;
        for particle in particles.iter_mut().filter(|particle| !particle.resting) {
            let key = (field, particle.id);
            if heap.picked(key) {
                let state = particle.state(state);
                let (elasticity, friction) = (self.elasticity.scalar(&state), self.friction.scalar(&state));
                let drop = 0.5 * GRAVITY * span * (span - dt);
                let along: [f32; 3] = std::array::from_fn(|axis| particle.velocity[axis] * span + down[axis] * drop);
                match surface.first_hit_meeting(particle.position, along, self.structure, self.media, self.objects) {
                    Some((hit, water)) => {
                        let t = fraction_along(particle.position, along, hit.point);
                        if t >= 1.0 / REACH_LOOK_AHEAD {
                            particle.collision_wait = t * span;
                        } else {
                            let (place, velocity) = reflect(hit, particle.velocity, elasticity, friction);
                            particle.position = place;
                            particle.velocity = velocity;
                            particle.rotation_rate *= 1.0 - friction;
                            particle.landed = hit.world_up > AT_REST_NORMAL_Z;
                            if !particle.colliding {
                                hits.push((particle.id, place, velocity));
                                particle.colliding = true;
                            }
                            if (dies && !water) || (dies_in_media && water) {
                                particle.age = 1.0;
                            }
                            particle.collision_wait = 0.0;
                        }
                    }
                    None => {
                        particle.collision_wait = -span;
                        particle.colliding = false;
                    }
                }
            }
            if particle.collision_wait > 0.0 {
                particle.collision_wait = (particle.collision_wait - dt).max(0.0);
            } else if particle.collision_wait < 0.0 {
                particle.collision_wait = (particle.collision_wait + dt).min(0.0);
            }
            let score = super::collision_heap::particle_priority(particle.position, particle.collision_wait, &terms.params, camera, dt);
            heap.insert(score, key);
        }
    }
}

impl ParticlePhysics {
    /// `c_particle_emitter_gpu::set_shader_update_state`: gravity, air
    /// friction and rotational friction, once for the emitter at its system's
    /// states.
    pub(super) fn on_card(&self, state: &ParticleState) -> [f32; 3] {
        let read = |property: &Option<ParticleProperty>| {
            property.as_ref().map(|property| property.scalar(state))
        };
        [
            read(&self.gravity).unwrap_or(1.0) * GRAVITY,
            read(&self.air_friction).unwrap_or(1.0),
            read(&self.rotational_friction).unwrap_or(0.0),
        ]
    }

    /// `c_particle_controller::update_particles_physics`: gravity takes
    /// `global_gravity_get() · dt · scale` off `m_velocity.k`, the world's z
    /// for a world system, which `down` is in the particles' space.
    pub(super) fn update(
        &self,
        particles: &mut [Particle],
        state: ParticleState,
        dt: f32,
        down: [f32; 3],
    ) {
        for particle in particles.iter_mut().filter(|particle| !particle.resting) {
            let state = particle.state(state);
            let read = |property: &Option<ParticleProperty>| {
                property.as_ref().map(|property| property.scalar(&state))
            };
            let pull = read(&self.gravity).unwrap_or(1.0) * GRAVITY * dt;
            particle.velocity = std::array::from_fn(|axis| particle.velocity[axis] + down[axis] * pull);
            let air = (read(&self.air_friction).unwrap_or(1.0) * dt).clamp(0.0, 1.0);
            particle.velocity = particle.velocity.map(|axis| axis - air * axis);
            let spin = (read(&self.rotational_friction).unwrap_or(0.0) * dt).clamp(0.0, 1.0);
            particle.rotation_rate -= spin * particle.rotation_rate;
        }
    }
}

impl ParticleFlock {
    /// A Halo 2 swarm that only avoids (every weight 0, speeds 0 to 100, the
    /// change unbounded), looking `reach` ahead, for a test.
    #[cfg(test)]
    pub(super) fn avoiding(reach: f32) -> Self {
        let fixed = |value: f32| ParticleProperty::fixed(value).expect("a constant");
        Self {
            separation_distance: fixed(1.0),
            separation_weight: fixed(0.0),
            cohesion_distance: fixed(0.0),
            cohesion_weight: fixed(0.0),
            alignment_weight: fixed(0.0),
            minimum_velocity: fixed(0.0),
            maximum_velocity: fixed(100.0),
            maximum_acceleration: fixed(1000.0),
            avoidance: Some(fixed(reach)),
            avoidance_layer: None,
        }
    }

    /// The same swarm casting on Havok layer `layer` (Halo 4's), for a test.
    #[cfg(test)]
    pub(super) fn on_layer(self, layer: u8) -> Self {
        Self { avoidance_layer: Some(layer), ..self }
    }

    /// Its avoidance's layer, and whether it avoids at all, for a test.
    #[cfg(test)]
    pub(super) fn avoids(&self) -> (bool, Option<u8>) {
        (self.avoidance.is_some(), self.avoidance_layer)
    }

    /// `update_particles_flocking`, over the processor's particles: those
    /// moved to the card are off its list. Avoidance is of a world the
    /// preview lacks.
    pub(super) fn update(
        &self,
        particles: &mut [Particle],
        base: ParticleState,
        home: [f32; 3],
        dt: f32,
        world: Option<&dyn ParticleSurface>,
    ) {
        let on_processor = |particle: &Particle| {
            (!particle.on_card).then_some((particle.position, particle.velocity))
        };
        let places: Vec<Option<([f32; 3], [f32; 3])>> =
            particles.iter().map(on_processor).collect();
        for (at, particle) in particles
            .iter_mut()
            .enumerate()
            .filter(|(_, particle)| !particle.on_card)
        {
            let state = particle.state(base);
            let distance_to = |other: &([f32; 3], [f32; 3])| {
                let delta = minus(other.0, particle.position);
                dot(delta, delta)
            };
            let others = places.iter().enumerate().filter(|(index, _)| *index != at);
            let neighbors = others.filter_map(|(_, neighbor)| neighbor.as_ref());
            // Each neighbour's distance worked out once, not twice per comparison.
            let neighbor = neighbors
                .map(|neighbor| (distance_to(neighbor), neighbor))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, neighbor)| neighbor);
            let mut force = [0.0; 3];
            let mut add =
                |amount: [f32; 3]| force = std::array::from_fn(|axis| force[axis] + amount[axis]);
            if let Some((place, velocity)) = neighbor {
                let weight = self.separation_weight.scalar(&state);
                if weight != 0.0 {
                    let toward = minus(*place, particle.position);
                    let ratio = dot(toward, toward).sqrt()
                        / self.separation_distance.scalar(&state).max(0.1);
                    let scale = if ratio < 1.0 { -ratio * weight } else { weight };
                    add(clamped_unit(toward).map(|axis| axis * scale));
                }
                let (mine, theirs) = (clamped_unit(particle.velocity), clamped_unit(*velocity));
                let weight = self.alignment_weight.scalar(&state);
                add(minus(theirs, mine).map(|axis| axis * weight));
            }
            let reach = self.cohesion_distance.scalar(&state);
            if reach > 0.0 {
                let toward = minus(home, particle.position);
                let weight =
                    self.cohesion_weight.scalar(&state) * dot(toward, toward).sqrt() / reach;
                add(clamped_unit(toward).map(|axis| axis * weight));
            }
            // Halo 2's avoidance (`sub_53E900`) and Halo 4's (MCC Sapien
            // 0x1406DDF80, `PhysicsRayCast` on layer 27): the world ahead
            // pushes back along its normal.
            if let (Some(avoidance), Some(world)) = (&self.avoidance, world) {
                let reach = avoidance.scalar(&state);
                let ahead = clamped_unit(particle.velocity).map(|axis| axis * reach);
                let hit = match self.avoidance_layer {
                    Some(layer) => world.first_hit_on_layer(particle.position, ahead, layer),
                    None => world.first_hit(particle.position, ahead),
                };
                if let Some(hit) = hit {
                    add(hit.normal);
                }
            }
            let mut change = force.map(|axis| axis * dt);
            let most = self.maximum_acceleration.scalar(&state);
            if dot(change, change).sqrt() > most {
                change = clamped_unit(change).map(|axis| axis * most);
            }
            let eased: [f32; 3] = std::array::from_fn(|axis| {
                (particle.velocity[axis] + change[axis]) * 0.25 + particle.velocity[axis] * 0.75
            });
            let (low, high) = (
                self.minimum_velocity.scalar(&state),
                self.maximum_velocity.scalar(&state),
            );
            let speed = dot(eased, eased).sqrt();
            particle.velocity = if speed > high {
                clamped_unit(eased).map(|axis| axis * high)
            } else if speed < low {
                clamped_unit(eased).map(|axis| axis * low)
            } else {
                eased
            };
        }
    }
}

/// `set_shader_update_state`'s three, each off without a physics controller.
#[derive(Debug)]
pub(in crate::app::model_preview) struct ParticlePhysics {
    pub(super) gravity: Option<ParticleProperty>,
    pub(super) air_friction: Option<ParticleProperty>,
    pub(super) rotational_friction: Option<ParticleProperty>,
}

/// Reach's `turbulence` movement, which `particle_update.hlsl` runs on the
/// card: after a particle moves and before it accelerates, it is pushed by a
/// texel of the movement's texture, picked by its birth time along u and its
/// fifth seed along v.
#[derive(Debug)]
pub(in crate::app::model_preview) struct ParticleTurbulence {
    /// Parameter 0, read for each particle: `_index_emitter_movement_turbulence`,
    /// from `get_parameter_by_id_indexed(turbulence, 0)` in `populate_gpu_data`
    /// (the 360's 0x82EE8350).
    pub(super) strength: ParticleProperty,
    /// `c_particle_emitter_gpu::frame_advance<update>` (the 360's 0x826CAF88):
    /// parameters 3, 4, 1 and 2, read once a frame at the system's states, as
    /// u's and v's scale and then their offsets.
    pub(super) xform: [ParticleProperty; 4],
    /// The movement's `turbulence texture`, decoded once.
    pub(super) image: TextureImage,
}

/// What tool's `postprocess_internal` gives a turbulence movement that, nor
/// its template, names a texture.
const DEFAULT_TURBULENCE: &str = "fx\\bitmaps\\turbulence\\default_turbulence";

/// A Reach emitter's `turbulence` movement, when its flags name one. Tool's
/// table (0x1427E4208) fills in a missing parameter 0 with 1, 1 and 2 with 0,
/// 3 with 1 and 4 with 0.3.
pub(super) fn read_turbulence(
    reader: &TagReader,
    emitter: TagStruct<'_>,
    flagged: impl Fn(&str) -> bool,
    seeds: &mut SeedAllocator,
) -> Option<ParticleTurbulence> {
    let movement = emitter
        .descend("particle movement")
        .filter(|_| flagged("turbulence"))?;
    let mut parameter = |id: i128, default: f32| {
        movement_parameter_or(reader, movement, "turbulence", id, default, seeds)
    };
    let strength = parameter(0, 1.0)?;
    let defaults = [(1, 0.0), (2, 0.0), (3, 1.0), (4, 0.3)];
    let [u_offset, v_offset, u_scale, v_scale] =
        defaults.map(|(id, default)| parameter(id, default));
    let named = |holder: TagStruct<'_>| {
        holder
            .read_tag_ref_path("turbulence texture")
            .filter(|path| !path.is_empty())
    };
    let template = movement
        .read_tag_ref_path("template")
        .filter(|path| !path.is_empty())
        .and_then(|path| reader.load(&path, "particle_physics", *b"pmov").ok());
    let path = named(movement)
        .or_else(|| template.as_ref().and_then(|tag| named(tag.root())))
        .unwrap_or_else(|| DEFAULT_TURBULENCE.to_owned());
    let image = match decode_image(reader, &path, SamplerKind::Texture2D, 0)? {
        Image::Flat(image) if image.whole() && image.width > 0 && image.height > 0 => image,
        _ => return None,
    };
    Some(ParticleTurbulence {
        strength,
        xform: [u_scale?, v_scale?, u_offset?, v_offset?],
        image,
    })
}

impl ParticleTurbulence {
    pub(super) fn xform(&self, state: &ParticleState) -> [f32; 4] {
        self.xform.each_ref().map(|property| property.scalar(state))
    }
}

/// `particle_update.hlsl`'s push: the texel at `(birth time, seed 5) · xform.xy
/// + xform.zw`, less a half, times `scale` (the strength over the frame).
pub(super) fn turbulence_push(
    image: &TextureImage,
    xform: [f32; 4],
    [birth, seed]: [f32; 2],
    scale: f32,
) -> [f32; 3] {
    let uv = [birth * xform[0] + xform[2], seed * xform[1] + xform[3]];
    sample_wrapped(image, uv).map(|channel| (channel - 0.5) * scale)
}

/// `tex2Dlod` at level 0 on the sampler the turbulence is bound with
/// (vertex sampler 22): address mode 0, wrap, and filter 2, bilinear
/// [inferred: Baboon reads those values so elsewhere].
pub(super) fn sample_wrapped(image: &TextureImage, [u, v]: [f32; 2]) -> [f32; 3] {
    let (width, height) = (image.width as i64, image.height as i64);
    let (x, y) = (u * width as f32 - 0.5, v * height as f32 - 0.5);
    let (left, top) = (x.floor(), y.floor());
    let (across, down) = (x - left, y - top);
    let texel = |column: i64, row: i64| -> [f32; 3] {
        let at = (row.rem_euclid(height) * width + column.rem_euclid(width)) as usize * 4;
        std::array::from_fn(|channel| image.rgba[at + channel] as f32 / 255.0)
    };
    let (left, top) = (left as i64, top as i64);
    let [a, b, c, d] = [
        texel(left, top),
        texel(left + 1, top),
        texel(left, top + 1),
        texel(left + 1, top + 1),
    ];
    std::array::from_fn(|channel| {
        let upper = a[channel] + (b[channel] - a[channel]) * across;
        let lower = c[channel] + (d[channel] - c[channel]) * across;
        upper + (lower - upper) * down
    })
}
