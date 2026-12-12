//! Emitters: their shapes, custom points, triggers and axes, and how an emitter is read.

use crate::app::model_preview::load::TagReader;
use super::look::{ParticleLook, unallocated_properties, used_states_of};
use super::movement::{
    ParticleCollider, ParticleFlock, ParticlePhysics, ParticleTurbulence, read_collider,
    read_flock, read_turbulence,
};
use super::property::{ParticleProperty, ParticleState};
use super::rules::{
    ParticleController, ParticleRules, ParticleUpdate, flagged_controllers, movement_parameter,
    particle_update,
};
use super::seeds::{ALLOCATED_STATES, SeedAllocator};
use super::sim::later_axis_scale;
use crate::app::model_preview::common::random::Random;
use super::{elements, has_flag};
use blam_tags::TagStruct;

/// `c_particle_emitter_definition`'s emission shapes, by option name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) enum EmissionShape {
    Sprayer,
    Disc,
    Globe,
    Implode,
    Tube,
    Halo,
    Debris,
    Line,
    ImpactContour,
    ImpactArea,
    Breakable,
    /// ODST's: from the points of the emitter's `custom shape`.
    CustomPoints,
    /// Reach's: anywhere in a box `emission radius` out each way.
    Cube,
    /// Reach's: along x from -1 to 1, out to `emission radius` around it.
    Cylinder,
    /// Reach's: as `Line`, drawn from the local random seed.
    UnweightedLine,
    /// Reach's: a box of `emission radius` that `axis scale` flattens.
    Plane,
    /// Halo 4's `planar orbit`: on a circle of `emission radius` about the
    /// emitter's x, heading along the circle (`sim::emit`).
    PlanarOrbit,
    /// Halo 4's `sphere orbit`: on a sphere of `emission radius`, heading
    /// square to the way out (`sim::emit`).
    SphereOrbit,
}

/// ODST's `s_particle_emitter_custom_points::s_point`, decompressed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct CustomPoint {
    pub(super) position: [f32; 3],
    pub(super) normal: [f32; 3],
}

/// A `particle_emitter_custom_points`.
fn read_custom_points(reader: &TagReader, emitter: TagStruct<'_>) -> Vec<CustomPoint> {
    let path = emitter
        .read_tag_ref_path("custom shape")
        .filter(|path| !path.is_empty());
    let tag = path.and_then(|path| {
        reader
            .load(&path, "particle_emitter_custom_points", *b"pecp")
            .ok()
    });
    let Some(tag) = tag else {
        return Vec::new();
    };
    let root = tag.root();
    let (scale, offset) = (
        root.read_vec3("compression scale"),
        root.read_vec3("compression offset"),
    );
    let word = |point: TagStruct<'_>, name: &str| point.read_int_any(name).unwrap_or(0) as f32;
    let points = elements(root, "points")
        .into_iter()
        .map(|point| CustomPoint {
            position: [
                word(point, "position_x") * scale.i + offset.i,
                word(point, "position_y") * scale.j + offset.j,
                word(point, "position_z") * scale.k + offset.k,
            ],
            normal: ["normal_x", "normal_y", "normal_z"].map(|name| word(point, name) / 127.0),
        });
    points.collect()
}

/// `initialize_particle`'s custom shape: `emission radius` chooses the point
/// and `emission angle` how far its normal leans to a random direction, in a
/// straight line rather than around the sphere.
pub(super) fn emit_from_points(
    points: &[CustomPoint],
    radius: f32,
    angle_degrees: f32,
    random: &mut Random,
) -> ([f32; 3], [f32; 3]) {
    if points.is_empty() {
        return ([0.0; 3], [0.0; 3]);
    }
    let at = ((points.len() as f32 * radius) as i32).clamp(0, points.len() as i32 - 1) as usize;
    let point = points[at];
    let stray = (angle_degrees / 180.0).clamp(0.0, 1.0);
    let toward = random.direction();
    (
        point.position,
        std::array::from_fn(|axis| (1.0 - stray) * point.normal[axis] + stray * toward[axis]),
    )
}

impl EmissionShape {
    pub(in crate::app::model_preview) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "sprayer" => Self::Sprayer,
            "disc" => Self::Disc,
            "globe" => Self::Globe,
            "implode" => Self::Implode,
            "tube" => Self::Tube,
            "halo" => Self::Halo,
            "debris" => Self::Debris,
            "line" => Self::Line,
            "custom points" => Self::CustomPoints,
            "impact contour" => Self::ImpactContour,
            "impact area" => Self::ImpactArea,
            "breakable surface" => Self::Breakable,
            "cube" => Self::Cube,
            "cylinder" => Self::Cylinder,
            "unweighted line" => Self::UnweightedLine,
            "plane" => Self::Plane,
            "planar orbit" => Self::PlanarOrbit,
            "sphere orbit" => Self::SphereOrbit,
            // Among the rest, `boat hull surface` and `jetwash`: Reach's
            // `particle_simulation_initialize_particle`, which needs a boat
            // or a jetwash simulation the preview does not run.
            _ => return None,
        })
    }
}

/// `e_particle_attachment_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) enum ParticleTrigger {
    Birth,
    Death,
    Collision,
    /// Halo 2's `attached particle systems`: made with the particle, they
    /// follow it, and their age runs over its lifespan (`sub_5E0850`).
    Carried,
}

/// `emission_axis_enum`, for what turns about an axis of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) enum ParticleAxis {
    Constant,
    Cone,
    Disc,
    Globe,
}

impl ParticleAxis {
    pub(in crate::app::model_preview) fn named(name: &str) -> Self {
        match name {
            "cone" => Self::Cone,
            "disc" => Self::Disc,
            "globe" => Self::Globe,
            _ => Self::Constant,
        }
    }

    /// `initialize_particle`'s, about `reference` of x, y and z: the turn
    /// drawn before the cone (Ares `particle_system_definitions.cpp` 365-367).
    pub(super) fn pick(self, reference: usize, angle: f32, random: &mut Random) -> [f32; 3] {
        let [i, j, k] = match self {
            Self::Constant => [1.0, 0.0, 0.0],
            Self::Cone => {
                let turn = random.range(0.0, std::f32::consts::TAU);
                let cone = random.range(0.0, angle.to_radians());
                [cone.cos(), turn.sin() * cone.sin(), turn.cos() * cone.sin()]
            }
            Self::Disc => {
                let turn = random.range(0.0, std::f32::consts::TAU);
                [0.0, turn.sin(), turn.cos()]
            }
            Self::Globe => random.direction(),
        };
        match reference {
            1 => [k, i, j],
            2 => [j, k, i],
            _ => [i, j, k],
        }
    }
}

#[derive(Debug)]
pub(in crate::app::model_preview) struct Emitter {
    pub(in crate::app::model_preview) update: ParticleUpdate,
    /// On the card, Reach's and Halo 4's self-acceleration is a straight lerp
    /// between its ends (Reach's `map_to_vector3d_range` has its slerp
    /// commented out; Halo 4's `ParticleMapToVector3dLerp`); Halo 3's and
    /// ODST's turn from one to the other.
    pub(in crate::app::model_preview) card_lerps: bool,
    /// `becomes gpu when at rest`: a particle that stops moves on to the card.
    pub(in crate::app::model_preview) card_at_rest: bool,
    /// What a pulse's count may fall short of a whole particle by and still
    /// make one: Halo 2's `c_particle_emitter::pulse` (0x68d160) spawns while
    /// `count + 0.0001 >= 1`; Halo 3's floors it.
    pub(in crate::app::model_preview) spawn_slack: f32,
    pub(in crate::app::model_preview) controllers: Vec<ParticleController>,
    pub(in crate::app::model_preview) shape: EmissionShape,
    pub(in crate::app::model_preview) points: Vec<CustomPoint>,
    pub(in crate::app::model_preview) scroll: [f32; 2],
    pub(in crate::app::model_preview) axis: ParticleAxis,
    pub(in crate::app::model_preview) reference_axis: usize,
    pub(in crate::app::model_preview) axis_angle: ParticleProperty,
    pub(in crate::app::model_preview) offset: ParticleProperty,
    pub(in crate::app::model_preview) direction: ParticleProperty,
    pub(in crate::app::model_preview) radius: ParticleProperty,
    pub(in crate::app::model_preview) angle: ParticleProperty,
    pub(in crate::app::model_preview) starting: ParticleProperty,
    pub(in crate::app::model_preview) most: ParticleProperty,
    pub(in crate::app::model_preview) rate: ParticleProperty,
    pub(in crate::app::model_preview) lifespan: ParticleProperty,
    pub(in crate::app::model_preview) acceleration: ParticleProperty,
    pub(in crate::app::model_preview) speed: ParticleProperty,
    pub(in crate::app::model_preview) rotation: ParticleProperty,
    pub(in crate::app::model_preview) rotation_rate: ParticleProperty,
    pub(in crate::app::model_preview) size: ParticleProperty,
    pub(in crate::app::model_preview) scale: ParticleProperty,
    pub(in crate::app::model_preview) tint: ParticleProperty,
    pub(in crate::app::model_preview) alpha: ParticleProperty,
    pub(in crate::app::model_preview) black_point: ParticleProperty,
    pub(in crate::app::model_preview) physics: Option<ParticlePhysics>,
    pub(in crate::app::model_preview) flock: Option<ParticleFlock>,
    /// Halo 2's `wind` movement (H2-FX-AUDIT, `sub_53FF00`).
    pub(in crate::app::model_preview) wind: Option<super::movement::ParticleWind>,
    pub(in crate::app::model_preview) collider: Option<ParticleCollider>,
    /// Halo 2's `looping particle`: another only when none are left.
    pub(in crate::app::model_preview) one_at_a_time: bool,
    /// Halo 2's `persistent particle`: age comes round, and nothing dies of it.
    pub(in crate::app::model_preview) persistent: bool,
    /// Without Halo 2's `spread between ticks`, a tick's all start at its end.
    pub(in crate::app::model_preview) bunched: bool,
    /// Halo 2's rotation is all in `rotation`, and what spins it reads the
    /// `particle rotation` input.
    pub(in crate::app::model_preview) rotation_given: bool,
    /// Reach's `volume emitter particle velocities are random`.
    pub(in crate::app::model_preview) volume_random: bool,
    /// Reach's `axis scale`; ones elsewhere.
    pub(in crate::app::model_preview) axis_scale: [f32; 3],
    /// Reach's `turbulence` movement, which only the card runs.
    pub(in crate::app::model_preview) turbulence: Option<ParticleTurbulence>,
    /// Halo 4's `global force` movement and the emitter's attractors and
    /// repulsors (H4-FX-2, [`super::global_force`]).
    pub(in crate::app::model_preview) global_force: Option<super::global_force::ParticleGlobalForce>,
    /// The game's own update terms.
    pub(in crate::app::model_preview) update_terms: Option<Box<dyn EmitterTerms>>,
    /// The radius `c_particle_emitter::submit` tests against the view
    /// around the emitter (with its location's bounding sphere): see
    /// [`emitter_bounding_radius`].
    pub(in crate::app::model_preview) bounding_radius: f32,
}

/// The radius `c_particle_emitter::submit` adds to its location's bounding
/// sphere for the visibility test (Ares `particle_emitter.cpp:459`; Halo 4
/// X 0x82A66720 reads +44): the emitter's `bounding radius estimate` as
/// stored, which Halo 3 keeps (Ares `m_bounding_radius`). The `override` is
/// not read at run time. Halo 4 works it out again at load
/// ([`h4_emitter_bounding_radius`]).
pub(in crate::app::model_preview) fn emitter_bounding_radius(emitter: TagStruct<'_>) -> f32 {
    emitter.read_real("bounding radius estimate").unwrap_or(0.0)
}

/// Halo 4's emitter bounding radius: `effect_postprocess` (X 0x831F5C58)
/// calls `c_particle_emitter_definition::calc_bounding_radius` (X
/// 0x83823978) on every emitter with `√2/2 × global size scale` (a particle
/// model's own bounding radius instead, × the same) and the global size
/// scale, which writes +44:
/// `(r · size · scale · max(scale x, scale y) + emission radius + life · v +
/// life² · a) × global`, each term the property's `get_max` (X 0x83828B68:
/// the clamp range's larger end, its low end for a constant), `v` the
/// initial velocity's, `a` the self-acceleration's less the physics
/// movement's air friction `get_min` (0 without physics), and `life` the
/// lifespan's, shortened to `v / −a` when `a` is negative. [A particle
/// model's bounding radius is not read: √2/2.]
pub(in crate::app::model_preview) fn h4_emitter_bounding_radius(emitter: TagStruct<'_>, global: f32) -> f32 {
    let most = |name: &str| emitter.descend(name).and_then(|holder| ParticleProperty::unallocated(holder)).map_or(0.0, |property| property.range_most());
    let least_friction = emitter
        .descend("particle movement")
        .filter(|movement| has_flag(*movement, "flags", "physics"))
        .map(|movement| {
            elements(movement, "movements")
                .into_iter()
                .find(|entry| entry.read_enum_option("type").as_deref() == Some("physics"))
                .and_then(|entry| {
                    elements(entry, "parameters")
                        .into_iter()
                        .find(|parameter| parameter.read_int_any("parameter id") == Some(1))
                        .and_then(|parameter| parameter.descend("property"))
                        .and_then(|holder| ParticleProperty::unallocated(holder))
                })
                .map_or(1.0, |property| property.range_least())
        })
        .unwrap_or(0.0);
    let base = std::f32::consts::FRAC_1_SQRT_2 * global;
    let speed = most("particle initial velocity").abs();
    let pull = most("particle self-acceleration").abs() - least_friction;
    let mut life = most("particle lifespan");
    if pull < 0.0 {
        life = life.min(-speed / pull);
    }
    let size = base * most("particle size") * most("particle scale") * most("particle scale x").max(most("particle scale y"));
    (size + most("emission radius") + (life * speed + life * life * pull)) * global
}

/// What a game's own update adds over the shared one, on each emitter: how
/// a particle ages, travels and sizes, and its alpha white point. Its
/// `Debug` is the emitter's.
pub(in crate::app::model_preview) trait EmitterTerms:
    std::fmt::Debug + Send + Sync
{
    /// A particle's age after the shared step brought it to `age`.
    fn age(&self, age: f32) -> f32;

    /// The step a frame of `dt` moves a particle along its velocity.
    fn travel(&self, dt: f32) -> f32;

    /// The size's and aspect's factors.
    fn size_and_aspect(&self, state: &ParticleState) -> [f32; 2];

    /// The alpha white point, where the emitter names one.
    fn white_point(&self) -> Option<&ParticleProperty>;

    /// What a new particle's place in the emitter's shape is scaled by
    /// before the emitter's frame takes it; 1 where the game scales none.
    fn spawn_scale(&self) -> f32 {
        1.0
    }
}

/// What the shared emitter reader has read that a game's terms build on:
/// the movement's `particles live forever` and `disable velocity`, and the
/// system's size scale (its own `size scale` times its effect's share,
/// `particles::system::effect_size_scale`).
#[derive(Debug, Clone, Copy)]
pub(in crate::app::model_preview) struct EmitterTermsRead {
    pub(in crate::app::model_preview) live_forever: bool,
    pub(in crate::app::model_preview) disable_velocity: bool,
    pub(in crate::app::model_preview) size_scale: f32,
}

/// A game's reader of its own [`EmitterTerms`] from an emitter.
pub(in crate::app::model_preview) type EmitterTermsReader =
    fn(TagStruct<'_>, EmitterTermsRead) -> Box<dyn EmitterTerms>;

/// A Halo 3 or ODST emitter's `physics` movement, when its flags name one:
/// gravity is parameter 0, air friction 1 and rotational friction 2.
fn read_physics(
    reader: &TagReader,
    emitter: TagStruct<'_>,
    flagged: impl Fn(&str) -> bool,
    seeds: &mut SeedAllocator,
) -> Option<ParticlePhysics> {
    let movement = emitter
        .descend("particle movement")
        .filter(|_| flagged("physics"))?;
    let mut parameter = |id: i128| movement_parameter(reader, movement, "physics", id, seeds);
    Some(ParticlePhysics {
        gravity: parameter(0),
        air_friction: parameter(1),
        rotational_friction: parameter(2),
    })
}

/// A Halo 2 `particle_physics`' physics movement, its own or its template's.
pub(in crate::app::model_preview) fn read_movement(
    reader: &TagReader,
    movement: TagStruct<'_>,
    seeds: &mut SeedAllocator,
) -> Option<ParticlePhysics> {
    let template = movement
        .read_tag_ref_path("template")
        .filter(|path| !path.is_empty())
        .and_then(|path| reader.load(&path, "particle_physics", *b"pmov").ok());
    let own = elements(movement, "movements");
    let movements = if own.is_empty() {
        template
            .as_ref()
            .map_or(Vec::new(), |tag| elements(tag.root(), "movements"))
    } else {
        own
    };
    let physics = movements
        .into_iter()
        .find(|entry| entry.read_enum_option("type").as_deref() == Some("physics"))?;
    let by_id = |id: i128, seeds: &mut SeedAllocator| {
        let parameters = elements(physics, "parameters");
        let found = parameters
            .into_iter()
            .find(|parameter| parameter.read_int_any("parameter id") == Some(id))?;
        ParticleProperty::named(found, "property", seeds)
    };
    Some(ParticlePhysics {
        gravity: by_id(0, seeds),
        air_friction: by_id(1, seeds),
        rotational_friction: by_id(2, seeds),
    })
}

/// An emitter's properties, in tag order.
pub(super) const EMITTER_PROPERTIES: [&str; 18] = [
    "translational offset",
    "relative direction",
    "emission radius",
    "emission angle",
    "emission axis angle",
    "particle starting count",
    "particle max count",
    "particle emission rate",
    "particle lifespan",
    "particle self-acceleration",
    "particle initial velocity",
    "particle rotation",
    "particle initial rotation rate",
    "particle size",
    "particle scale",
    "particle tint",
    "particle alpha",
    "particle alpha black point",
];

/// The order an emitter's properties take their seeds in, by
/// [`EMITTER_PROPERTIES`]: Reach's `effect_postprocess` (tool 0x140DD5070)
/// goes in tag order, and Halo 3's and ODST's allocate `emission axis angle`
/// last.
pub(super) fn emitter_seed_order(later_postprocess: bool) -> [usize; 18] {
    std::array::from_fn(|at| match at {
        _ if later_postprocess => at,
        0..4 => at,
        4..17 => at + 1,
        _ => 4,
    })
}

/// A Halo 3, ODST or Reach emitter of `look`'s particles; `system_flagged`
/// reads its system's flags.
pub(super) fn read_emitter(
    reader: &TagReader,
    emitter: TagStruct<'_>,
    system_flagged: impl Fn(&str) -> bool,
    look: &ParticleLook,
    (size_scale, effect_size): (f32, f32),
) -> Option<Emitter> {
    // Halo 4 seeds and moves as Reach does, with terms of its own.
    let rules = ParticleRules::of(reader.source.game());
    let shape = EmissionShape::named(
        &emitter
            .read_enum_option("emission shape")
            .unwrap_or_default(),
    )?;
    let mut properties = unallocated_properties(emitter, EMITTER_PROPERTIES)?;
    let movement = emitter.descend("particle movement");
    let movement_flagged =
        |wanted: &str| movement.is_some_and(|movement| has_flag(movement, "flags", wanted));
    let (live_forever, disable_velocity) = (
        system_flagged("particles live forever"),
        system_flagged("disable velocity"),
    );
    let (update, card_at_rest) =
        particle_update(system_flagged, look.any_attachments, movement_flagged);
    let controllers = flagged_controllers(movement_flagged);
    let (physics, flock, collider, turbulence);
    let mut wind = None;
    let mut wind_used = 0;
    let mut global_force = None;
    if rules.postprocess_seeds {
        // `c_particle_controller::fully_index_parameters_and_postprocess`
        // (tool 0x140DD92D0): each controller first, with a mask of its own.
        // The preview reads no wind, nor swarm's parameter 5, so what those
        // take is not counted.
        let mut seeds = [(); 4].map(|_| SeedAllocator::by_taken_controller());
        physics = read_physics(reader, emitter, movement_flagged, &mut seeds[0]);
        flock = read_flock(reader, emitter, movement_flagged, &mut seeds[1]);
        collider = if reader.rules().particles.collision_budget {
            super::movement::read_reach_collider(reader, emitter, movement_flagged, &mut seeds[2])
        } else {
            read_collider(reader, emitter, movement_flagged, &mut seeds[2])
        };
        turbulence = read_turbulence(reader, emitter, movement_flagged, &mut seeds[3]);
        // REACH-FX-AUDIT: Reach's and Halo 4's wind, its own mask too.
        if reader.rules().particles.collision_budget {
            let mut wind_seeds = SeedAllocator::by_taken_controller();
            wind = super::movement::read_reach_wind(reader, emitter, movement_flagged, &mut wind_seeds);
            wind_used = wind_seeds.used();
        }
        // H4-FX-2: Halo 4's global force, its own mask too.
        {
            let mut force_seeds = SeedAllocator::by_taken_controller();
            global_force = super::global_force::read_global_force(reader, emitter, movement_flagged, &mut force_seeds);
            wind_used |= force_seeds.used();
        }
        // `get_used_particle_states` (0x140DD9B40) of the movement, the
        // emitter's own postprocess (0x140AE36E0), then its particle's.
        let movement_used = seeds.iter().fold(wind_used, |used, seeds| used | seeds.used());
        let own = (movement_used | used_states_of(&properties)) & ALLOCATED_STATES;
        let mut seeds = SeedAllocator::by_taken(own | look.used_states);
        for at in emitter_seed_order(true) {
            properties[at].allocate(&mut seeds);
        }
    } else {
        let mut seeds = SeedAllocator::counting();
        for at in emitter_seed_order(false) {
            properties[at].allocate(&mut seeds);
        }
        physics = read_physics(reader, emitter, movement_flagged, &mut seeds);
        flock = read_flock(reader, emitter, movement_flagged, &mut seeds);
        collider = read_collider(reader, emitter, movement_flagged, &mut seeds);
        turbulence = None;
    }
    let [
        offset,
        direction,
        radius,
        angle,
        axis_angle,
        starting,
        most,
        rate,
        lifespan,
        acceleration,
        speed,
        rotation,
        rotation_rate,
        size,
        scale,
        tint,
        alpha,
        black_point,
    ] = properties;
    let scroll = emitter.read_vec2("uv scrolling");
    let raw_scale = emitter.read_point3d("axis scale");
    Some(Emitter {
        // Halo 4 (the game with update terms of its own) works it out at
        // load; the others keep the tag's.
        bounding_radius: if rules.read_emitter_terms.is_some() { h4_emitter_bounding_radius(emitter, effect_size) } else { emitter_bounding_radius(emitter) },
        update,
        card_lerps: rules.card_lerps,
        card_at_rest,
        spawn_slack: 0.0,
        axis: ParticleAxis::named(
            &emitter
                .read_enum_option("particle axis (for models)")
                .unwrap_or_default(),
        ),
        reference_axis: match emitter
            .read_enum_option("particle reference axis")
            .as_deref()
        {
            Some("y") => 1,
            Some("z") => 2,
            _ => 0,
        },
        axis_angle,
        scroll: [scroll.i, scroll.j],
        controllers,
        points: read_custom_points(reader, emitter),
        shape,
        offset,
        direction,
        radius,
        angle,
        starting,
        most,
        rate,
        lifespan,
        acceleration,
        speed,
        rotation,
        rotation_rate,
        size,
        scale,
        tint,
        alpha,
        black_point,
        physics,
        flock,
        wind,
        collider,
        one_at_a_time: false,
        persistent: false,
        bunched: false,
        rotation_given: false,
        volume_random: rules.random_volume_velocities
            && has_flag(
                emitter,
                "emitter flags",
                "volume emitter particle velocities are random",
            ),
        axis_scale: if rules.scales_axes {
            later_axis_scale([raw_scale.x, raw_scale.y, raw_scale.z])
        } else {
            [1.0; 3]
        },
        turbulence,
        global_force,
        update_terms: rules.read_emitter_terms.map(|read| {
            let read_so_far = EmitterTermsRead {
                live_forever,
                disable_velocity,
                size_scale,
            };
            read(emitter, read_so_far)
        }),
    })
}
