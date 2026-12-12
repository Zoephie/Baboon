//! The running effects and their particle field: spawning parts and systems, generating particles, a tick at a time.

use crate::app::model_preview::common::clock::{SimClock, frame_steps, resume_point};
use super::draw::{CeParticleQuad, sprite_basis};
use crate::app::model_preview::ce::options::{FadeMode, ParticleOrientation};
use super::events::{CeEventPlays, integral, set_event, update_effect};
use super::particle::{BACKWARDS, MIRROR_U, MIRROR_V, next_sequence, update_particle};
use super::place::{CeEffectAt, CeLocation, CeSpawn};
use super::read::CeEffectDef;
use super::{
    CeLight, CePctlQuad, CeRandom, CeRunningSystem, CeTicks, FramebufferBlend,
    MOST_SYSTEM_PARTICLES, PRE_ROLL, STEP, ViewFrame, cross, dot, new_unattached, perpendicular,
    posed_on, rgb_colors_interpolate, unattached_quads, unit_or_unchanged, update_unattached,
    UnattachedStart,
};
use crate::app::model_preview::common::math::rotate_about_scaled_last;
use blam_tags::TagStruct;
use std::sync::Arc;
use crate::app::model_preview::common::point_physics::Ground;
use crate::app::model_preview::particles::ParticleSurface;

/// `effect_update` runs at most this many events in a tick.
pub(super) const MOST_EVENTS_A_TICK: usize = 8;

/// The game's pool is shared by the whole level.
pub(crate) const MOST_PARTICLES: usize = 1024;

/// `effect_datum`, the parts the preview keeps.
#[derive(Debug, Clone)]
pub(super) struct RunningEffect {
    pub(super) event: usize,
    pub(super) in_event: bool,
    pub(super) time: f32,
    pub(super) duration: f32,
    pub(super) last_fraction: f32,
    pub(super) counts: Vec<f32>,
    pub(super) finished: bool,
    pub(super) stopping: bool,
    /// Deleted by `effect_update`: finished and never set going again.
    pub(super) deleted: bool,
    pub(super) scale_a: f32,
    pub(super) scale_b: f32,
    pub(super) color: [f32; 3],
}

/// `particle_datum`, the parts the preview keeps.
#[derive(Debug, Clone)]
pub(super) struct CeParticle {
    effect: usize,
    def: usize,
    /// The node it rides, when `stay attached to marker`; place and
    /// direction are then the node's.
    pub(super) node: Option<usize>,
    pub(super) place: [f32; 3],
    pub(super) direction: [f32; 3],
    pub(super) velocity: [f32; 3],
    pub(super) age: f32,
    pub(super) lifespan: f32,
    pub(super) frame_time: f32,
    pub(super) frame_span: f32,
    pub(super) sequence: i32,
    pub(super) frame: i32,
    pub(super) phase: u8,
    pub(super) rotation: f32,
    pub(super) angular_velocity: f32,
    pub(super) radius: f32,
    /// Alpha, then red, green and blue.
    color: [f32; 4],
    pub(super) flags: u8,
    /// Render frames since `render_particles` last drew it.
    undrawn: u32,
}

impl CeParticle {
    /// Its place, direction and velocity where they are drawn: posed on its
    /// node for one that stays attached to its marker, which keeps them in
    /// the node's space, else as they are.
    fn posed(&self, bones: Option<&[[f32; 4]]>) -> ([f32; 3], [f32; 3], [f32; 3]) {
        match self.node {
            Some(node) => {
                let (place, direction) = posed_on(node, self.place, self.direction, bones);
                let (_, velocity) = posed_on(node, self.place, self.velocity, bones);
                (place, direction, velocity)
            }
            None => (self.place, self.direction, self.velocity),
        }
    }
}

/// What one game frame's step of the particles goes by: the object's pose,
/// the ground, the frame's length, the ticks it ran, and how many particles
/// of the shared array other fields hold.
#[derive(Clone, Copy)]
struct FrameStep<'a> {
    bones: Option<&'a [[f32; 4]]>,
    ground: Ground<'a>,
    dt: f32,
    ticked: f32,
    others: usize,
}

/// `particles_update` (360 and MCC) deletes a particle not drawn for more
/// than this many render frames; `render_particles` leaves one at or below
/// its `fade end size` on screen undrawn, so small and distant ones die.
const MOST_UNDRAWN_FRAMES: u32 = 15;

/// Where an effect's light part can make a light ([`CeEffectSim::light_places`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CeLightPlace {
    /// [`def_key`] of the effect.
    pub(crate) effect: usize,
    pub(crate) light: usize,
    pub(crate) node: usize,
    pub(crate) position: [f32; 3],
    pub(crate) forward: [f32; 3],
}

/// A light an effect's part made: `light_new_unattached` on its location.
#[derive(Debug, Clone)]
pub(super) struct CeRunningLight {
    effect: usize,
    def: usize,
    node: usize,
    position: [f32; 3],
    forward: [f32; 3],
    /// The tick it was made.
    born: u32,
    scale: f32,
}

/// What `light_particle` (MCC tag_test `0x7F9BE0`) finds under a point of
/// the object's space: `(light, diffuse)`. A level gives one
/// (`blam_sim::render::render_objects_static_lighting_halo1::light_particle`
/// on the structure); without it, as in an object preview, both are the
/// grey the game starts from.
#[derive(Clone)]
pub(crate) struct CeParticleLight(pub(crate) Arc<dyn Fn([f32; 3]) -> ([f32; 3], [f32; 3]) + Send + Sync>);

impl std::fmt::Debug for CeParticleLight {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CeParticleLight")
    }
}

impl CeParticleLight {
    /// `(light, diffuse)` at `point`, or grey without a sampler.
    pub(crate) fn at(light: Option<&Self>, point: [f32; 3]) -> ([f32; 3], [f32; 3]) {
        light.map_or(([PARTICLE_GREY; 3], [PARTICLE_GREY; 3]), |light| (light.0)(point))
    }
}

/// Every effect's particles, carried from frame to frame.
#[derive(Debug, Default)]
pub(crate) struct CeParticleField {
    /// What lights the particles and systems it makes.
    light: Option<CeParticleLight>,
    /// What its particles and systems land on (a level's structure), in
    /// place of the ground plane.
    surface: Option<Arc<dyn ParticleSurface>>,
    /// The level's water (none in an object preview).
    water: Option<CeWater>,
    /// What makes a `decal` part's decals in a level (none in an object
    /// preview, where the requests alone are kept).
    decal_maker: Option<CeDecalMaker>,
    /// The decals its effects' `decal` parts asked for, in the order made.
    decals: Vec<CeDecalRequest>,
    /// The clock time tick 0 stands at (the last restart's start).
    started_at: f32,
    clock: SimClock,
    effects: Vec<RunningEffect>,
    particles: Vec<CeParticle>,
    lights: Vec<CeRunningLight>,
    /// Particle systems parts have made: the effect, which of its systems,
    /// and the system as it runs.
    systems: Vec<(usize, usize, CeRunningSystem)>,
    /// Effects particles and the panel's plays have made, after the
    /// object's in every index.
    spawned: Vec<CeEffectAt>,
    /// How many plays of each event effect have been made.
    played: Vec<u32>,
    /// `game_time_get`.
    pub(super) tick: u32,
    owed: CeTicks,
    /// The effects' and particles' draws, seeded at each restart.
    random: CeRandom,
    /// The particle systems' draws, seeded at each restart.
    system_random: CeRandom,
    /// What drawing picks at random (a system particle's first sprite),
    /// apart from the simulation's seeds, so that how many times a frame is
    /// drawn (a tiled snapshot draws it once per tile) leaves the
    /// simulation's draws where they were.
    draw_random: CeRandom,
    /// The clock time the particles' undrawn frames were last counted at:
    /// a frame drawn again at the same time counts once.
    counted_at: Option<f32>,
}

/// The object's effects followed by those particles and plays have made,
/// read in place: one index runs across both, as the effect numbers that
/// particles, lights and systems carry do. Reading through this instead of a
/// joined copy keeps each frame step from cloning every effect's locations.
#[derive(Debug)]
pub(super) struct Chained<'a, T> {
    own: &'a [T],
    spawned: &'a [T],
}

impl<T> Clone for Chained<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Chained<'_, T> {}

impl<'a, T> Chained<'a, T> {
    pub(super) fn new(own: &'a [T], spawned: &'a [T]) -> Self {
        Self { own, spawned }
    }

    pub(super) fn get(self, index: usize) -> Option<&'a T> {
        match self.own.get(index) {
            Some(item) => Some(item),
            None => self.spawned.get(index - self.own.len()),
        }
    }

    pub(super) fn iter(self) -> impl Iterator<Item = &'a T> {
        self.own.iter().chain(self.spawned)
    }
}

type EffectList<'a> = Chained<'a, CeEffectAt>;

/// What an attached effect reads of its object.
pub(crate) struct CeObjectInputs {
    pub(crate) outputs: [f32; 4],
    /// Which outputs are on.
    pub(crate) active: [bool; 4],
    pub(crate) change_colors: [[f32; 3]; 4],
}

/// A range's lower bound and delta, each times the scales its `A` and `B`
/// pairs name.
pub(super) fn scaled(
    value: [f32; 2],
    effect: &RunningEffect,
    a: [bool; 2],
    b: [bool; 2],
) -> [f32; 2] {
    let mut lower = value[0];
    let mut delta = value[1] - value[0];
    if a[0] {
        lower *= effect.scale_a;
    }
    if b[0] {
        lower *= effect.scale_b;
    }
    if a[1] {
        delta *= effect.scale_a;
    }
    if b[1] {
        delta *= effect.scale_b;
    }
    [lower, delta]
}

fn turn_by_location(location: &CeLocation, local: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|at| {
        (0..3)
            .map(|row| location.axes[row][at] * local[row])
            .sum::<f32>()
    })
}

impl CeParticleField {
    /// How many particles the systems its effects made hold.
    pub(crate) fn system_particle_count(&self) -> usize {
        self.systems
            .iter()
            .map(|(_, _, running)| running.particle_count())
            .sum()
    }

    /// Step every effect and particle to `time`, a frame at a time: each
    /// frame first runs the ticks it owes, `effects_update` being in
    /// `game_tick`, then moves particles and systems by its own time, as
    /// `game_frame` does. `others` particles of the systems' shared array are
    /// in the object's attached systems. Each new play in `plays` starts a
    /// copy of its event effect.
    pub(crate) fn advance(
        &mut self,
        effects: &[CeEffectAt],
        plays: &CeEventPlays,
        inputs: impl Fn(u8) -> CeObjectInputs,
        to: CeAdvanceTo<'_>,
        others: usize,
    ) {
        let CeAdvanceTo { bones, ground, time, load } = to;
        let surface = self.surface.clone();
        let water = self.water.clone();
        let current = water.as_ref().map(|water| Arc::clone(&water.current));
        let ground = Ground { height: ground, surface: surface.as_deref(), water: current.as_deref() };
        let own = effects.len();
        // The clock first, so it takes the load whatever else restarts it.
        if self.clock.needs_reset(time, load) || self.effects.len() != own + self.spawned.len() {
            self.effects = effects.iter().map(|_| new_running()).collect();
            self.particles.clear();
            self.lights.clear();
            self.systems.clear();
            self.spawned.clear();
            self.decals.clear();
            // Plays made before the restart are not made again.
            self.played.clone_from(&plays.counts);
            self.system_random = CeRandom::seeded(0x5eed_4321);
            self.draw_random = CeRandom::seeded(0x5eed_d4a3);
            self.counted_at = None;
            self.tick = 0;
            self.owed = CeTicks::default();
            self.random = CeRandom(0x1234_5678);
            for (running, effect) in self.effects.iter_mut().zip(effects) {
                set_event(running, &effect.def, 0, &mut self.random);
            }
            self.clock.start(time - PRE_ROLL);
            self.started_at = time - PRE_ROLL;
        }
        let Some(now) = self.clock.last() else {
            return;
        };
        let now = resume_point(now, time, PRE_ROLL);
        // Copied out for the steps, which borrow the field, and put back.
        let mut random = self.random;
        self.play_events(effects, plays, &mut random);
        for dt in frame_steps(now, time) {
            // The spawned effects are lent out for the step, so the step can
            // read them while it changes the particles and running effects.
            let spawned = std::mem::take(&mut self.spawned);
            let list = EffectList::new(effects, &spawned);
            let ticks = self.owed.run(dt);
            for _ in 0..ticks {
                self.tick_effects(list, &inputs, bones, ground, others, &mut random);
            }
            let made = self.frame_parts(
                list,
                FrameStep {
                    bones,
                    ground,
                    dt,
                    ticked: ticks as f32 * STEP,
                    others,
                },
                &mut random,
            );
            self.spawned = spawned;
            self.adopt_spawned(made, &mut random);
            self.forget_spawned(own);
        }
        self.clock.record(time);
        self.random = random;
    }

    /// Land what it makes on `surface` (a level's structure) in place of
    /// the ground plane.
    pub(crate) fn set_surface(&mut self, surface: Option<Arc<dyn ParticleSurface>>) {
        self.surface = surface;
    }

    /// The decals asked for since the last restart (a level makes them on
    /// its structure).
    pub(crate) fn decal_requests(&self) -> &[CeDecalRequest] {
        &self.decals
    }

    /// The clock time a request's tick stands at.
    pub(crate) fn time_of_tick(&self, tick: u32) -> f32 {
        self.started_at + tick as f32 * STEP
    }

    /// The level's water, which decides `create in` and the water and air
    /// deaths.
    pub(crate) fn set_water(&mut self, water: Option<CeWater>) {
        self.water = water;
    }

    /// Make each `decal` part's decals from now on with `maker` (a level's
    /// structure), inline, from the effects' own random.
    pub(crate) fn set_decal_maker(&mut self, maker: Option<CeDecalMaker>) {
        self.decal_maker = maker;
    }

    /// Light what it makes from now on by `light` (a level's structure).
    pub(crate) fn set_light(&mut self, light: Option<CeParticleLight>) {
        self.light = light;
    }

    /// How many particles are alive.
    #[cfg(test)]
    pub(crate) fn particle_count(&self) -> usize {
        self.particles.len()
    }

    /// Whether anything the object's own `own` effects did not make is still
    /// running: what plays and particles made, and what those left.
    pub(crate) fn runs_played(&self, own: usize) -> bool {
        !self.spawned.is_empty()
            || self.particles.iter().any(|particle| particle.effect >= own)
            || self.lights.iter().any(|light| light.effect >= own)
            || self.systems.iter().any(|(effect, _, _)| *effect >= own)
    }

    /// `effect_new_from_object` for each play not yet made: a copy of the
    /// event's effect on the object's markers, at the plays' scales, white,
    /// at rest, among those particles have made.
    fn play_events(&mut self, effects: &[CeEffectAt], plays: &CeEventPlays, random: &mut CeRandom) {
        self.played.resize(effects.len(), 0);
        for (index, effect) in effects.iter().enumerate() {
            let wanted = plays.counts.get(index).copied().unwrap_or(0);
            let made = std::mem::replace(&mut self.played[index], wanted);
            if effect.event.is_none() {
                continue;
            }
            for _ in made..wanted {
                // Full, every play fired now is dropped, as the game fails to
                // allocate it: the later effects' counts still catch up
                // above, or their plays would come out late once room frees.
                if self.spawned.len() >= MOST_SPAWNED {
                    break;
                }
                let spawn = CeSpawn {
                    scales: plays.scales,
                    color: [1.0; 3],
                    velocity: [0.0; 3],
                };
                let copy = CeEffectAt {
                    spawn: Some(spawn),
                    event: None,
                    ..effect.clone()
                };
                let mut running = new_running();
                set_event(&mut running, &copy.def, 0, random);
                self.effects.push(running);
                self.spawned.push(copy);
            }
        }
    }

    /// One `game_tick` of `effects_update`: every effect's events, and the
    /// lights past their duration let go.
    fn tick_effects(
        &mut self,
        effects: EffectList<'_>,
        inputs: &impl Fn(u8) -> CeObjectInputs,
        bones: Option<&[[f32; 4]]>,
        ground: Ground<'_>,
        others: usize,
        random: &mut CeRandom,
    ) {
        self.tick += 1;
        let mut system_room =
            MOST_SYSTEM_PARTICLES.saturating_sub(self.system_particle_count() + others);
        for (index, effect) in effects.iter().enumerate() {
            // An event's own effect only stands for its plays.
            if effect.event.is_some() {
                continue;
            }
            let state = inputs(effect.object);
            let running = &mut self.effects[index];
            let system_random = &mut self.system_random;
            let made = Made {
                particles: &mut self.particles,
                lights: &mut self.lights,
                systems: &mut self.systems,
                system_random,
                system_room: &mut system_room,
                ground,
                tick: self.tick,
                bones,
                light: self.light.as_ref(),
                water: self.water.as_ref(),
                decals: &mut self.decals,
                decal_maker: self.decal_maker.as_ref(),
            };
            update_effect(index, running, effect, &state, made, random, STEP);
        }
        // `lights_preprocess_scene` lets go of those past their duration.
        let tick = self.tick;
        self.lights.retain(|light| {
            let def = effects
                .get(light.effect)
                .and_then(|effect| effect.def.lights.get(light.def));
            def.is_some_and(|def| def.alive(tick - light.born))
        });
    }

    /// One `game_frame`, `dt` long, after `ticked` of ticks:
    /// `particle_systems_update` by the frame, then, only when ticks ran,
    /// `particles_update` by them, with the effects what they hit and died
    /// of make. A particle that steps a frame per update steps one per tick.
    /// Returns the effects particles made, for [`Self::adopt_spawned`].
    fn frame_parts(
        &mut self,
        effects: EffectList<'_>,
        step: FrameStep<'_>,
        random: &mut CeRandom,
    ) -> Vec<CeEffectAt> {
        let FrameStep {
            bones,
            ground,
            dt,
            ticked,
            others,
        } = step;
        let mut system_room =
            MOST_SYSTEM_PARTICLES.saturating_sub(self.system_particle_count() + others);
        // Those with no type in a state go.
        let system_random = &mut self.system_random;
        self.systems.retain_mut(|(effect, def, running)| {
            effects
                .get(*effect)
                .and_then(|effect| effect.def.systems.get(*def))
                .is_some_and(|def| {
                    update_unattached(def, running, ground, dt, system_random, &mut system_room)
                })
        });
        // `game_frame` runs `particles_update` only when ticks have.
        let mut made: Vec<CeEffectAt> = Vec::new();
        if ticked <= 0.0 {
            return made;
        }
        self.particles.retain_mut(|particle| {
            if particle.undrawn > MOST_UNDRAWN_FRAMES {
                return false;
            }
            let Some(effect) = effects.get(particle.effect) else {
                return false;
            };
            let def = &effect.def.particles[particle.def];
            let (fate, collided) = update_particle(particle, def, random, ground, ticked);
            // `particle_effect_new` for what it hit, then what it died of.
            if let (Some(scale), Some(effect)) = (collided, &def.collision_effect) {
                made.extend(spawn_effect(effect, particle, scale, bones));
            }
            if let (Fate::Died, Some(effect)) = (fate, &def.death_effect) {
                made.extend(spawn_effect(effect, particle, 0.0, bones));
            }
            fate == Fate::Alive
        });
        made
    }

    /// Starts the effects a frame's particles made, after those already
    /// spawned, up to the cap.
    fn adopt_spawned(&mut self, made: Vec<CeEffectAt>, random: &mut CeRandom) {
        for effect in made {
            if self.spawned.len() >= MOST_SPAWNED {
                break;
            }
            let mut running = new_running();
            set_event(&mut running, &effect.def, 0, random);
            self.effects.push(running);
            self.spawned.push(effect);
        }
    }

    /// Lets go of the effects particles made that have run their events and
    /// left nothing behind, renumbering what came after them. `first` is
    /// how many are the object's own.
    fn forget_spawned(&mut self, first: usize) {
        let total = self.effects.len();
        let mut used = vec![false; total];
        for particle in &self.particles {
            used[particle.effect] = true;
        }
        for light in &self.lights {
            used[light.effect] = true;
        }
        for (effect, _, _) in &self.systems {
            used[*effect] = true;
        }
        let gone: Vec<bool> = (0..total)
            .map(|at| at >= first && self.effects[at].finished && !used[at])
            .collect();
        if !gone.contains(&true) {
            return;
        }
        let mut renumbered = Vec::with_capacity(total);
        let mut next = 0;
        for &dropped in &gone {
            renumbered.push(next);
            if !dropped {
                next += 1;
            }
        }
        let effects = std::mem::take(&mut self.effects);
        self.effects = effects
            .into_iter()
            .zip(&gone)
            .filter(|(_, dropped)| !**dropped)
            .map(|(effect, _)| effect)
            .collect();
        let spawned = std::mem::take(&mut self.spawned);
        self.spawned = spawned
            .into_iter()
            .zip(&gone[first..])
            .filter(|(_, dropped)| !**dropped)
            .map(|(effect, _)| effect)
            .collect();
        for particle in &mut self.particles {
            particle.effect = renumbered[particle.effect];
        }
        for light in &mut self.lights {
            light.effect = renumbered[light.effect];
        }
        for (effect, _, _) in &mut self.systems {
            *effect = renumbered[*effect];
        }
    }

    /// The sprites of the particle systems effects' parts have made, with
    /// the effect and system each came from.
    pub(crate) fn system_quads(
        &mut self,
        effects: &[CeEffectAt],
        view: &ViewFrame,
        pixel: impl Fn([f32; 3]) -> f32,
    ) -> Vec<(usize, usize, CePctlQuad)> {
        let effects = EffectList::new(effects, &self.spawned);
        let mut quads = Vec::new();
        let time = self.tick as f32 * STEP;
        let random = &mut self.draw_random;
        for (effect, def, running) in &mut self.systems {
            let Some(at) = effects.get(*effect) else {
                continue;
            };
            let Some(system) = at.def.systems.get(*def) else {
                continue;
            };
            // Each system numbers its groups from nought.
            let base = quads.len();
            for mut quad in unattached_quads(system, running, 0, view, &pixel, random, time) {
                quad.group += base;
                quads.push((def_key(&at.def), *def, quad));
            }
        }
        quads
    }

    /// Every place a light part of `effects` (the object's own effects, not
    /// those its particles spawn) can make a light: the effect's key, the
    /// light, and the location instance's node, position and forward, as
    /// [`generate_parts`] makes them; each once.
    pub(crate) fn light_places(effects: &[CeEffectAt]) -> Vec<CeLightPlace> {
        let mut out: Vec<CeLightPlace> = Vec::new();
        for effect in effects {
            for event in &effect.def.events {
                for part in &event.lights {
                    let Some(instances) = effect.locations.get(part.location) else { continue };
                    for instance in instances {
                        let place = CeLightPlace { effect: def_key(&effect.def), light: part.light, node: instance.node, position: instance.position, forward: instance.axes[0] };
                        if !out.contains(&place) {
                            out.push(place);
                        }
                    }
                }
            }
        }
        out
    }

    /// The values of the lights now at `place`, newest first ([`Self::lights`]'
    /// values): one each, as the game has one light each (an effect that
    /// loops can make the next before the last is gone).
    pub(crate) fn light_values_at(&self, effects: &[CeEffectAt], place: &CeLightPlace) -> Vec<f32> {
        let list = EffectList::new(effects, &self.spawned);
        let mut found: Vec<(u32, f32)> = self
            .lights
            .iter()
            .filter(|light| light.def == place.light && light.node == place.node && light.position == place.position)
            .filter_map(|light| {
                let effect = list.get(light.effect)?;
                if def_key(&effect.def) != place.effect {
                    return None;
                }
                let made = effect.def.lights.get(light.def)?.at(effect.object, light.node, light.position, light.forward, self.tick - light.born, light.scale)?;
                Some((light.born, made.placed().3?))
            })
            .collect();
        found.sort_by(|a, b| b.0.cmp(&a.0));
        found.into_iter().map(|(_, value)| value).collect()
    }

    /// The lights effects' parts have made, as `lights_preprocess_scene`
    /// has them now, with the effect and light each came from.
    pub(crate) fn lights(&self, effects: &[CeEffectAt]) -> Vec<(usize, usize, CeLight)> {
        let effects = EffectList::new(effects, &self.spawned);
        self.lights
            .iter()
            .filter_map(|light| {
                let effect = effects.get(light.effect)?;
                let def = effect.def.lights.get(light.def)?;
                let made = def.at(
                    effect.object,
                    light.node,
                    light.position,
                    light.forward,
                    self.tick - light.born,
                    light.scale,
                )?;
                Some((def_key(&effect.def), light.def, made))
            })
            .collect()
    }

    /// `render_particles` and `build_sprite`: each particle's quad, with
    /// what `pixels` says a sphere of a radius at a point covers on screen,
    /// counting the frames each goes undrawn, once per clock time however
    /// many times it is drawn there.
    pub(crate) fn quads(
        &mut self,
        effects: &[CeEffectAt],
        bones: Option<&[[f32; 4]]>,
        view: &ViewFrame,
        pixels: impl Fn([f32; 3], f32) -> f32,
    ) -> Vec<CeParticleQuad> {
        let effects = EffectList::new(effects, &self.spawned);
        let mut quads = Vec::new();
        // Each quad's kind's second map, beside it, so the pass below needn't
        // find the quad's effect again.
        let mut secondaries: Vec<Option<Arc<super::CeSecondaryMap>>> =
            Vec::new();
        // `render_particles` gives a particle's shader the average radius of
        // its kind drawn with it: sum and count, by effect and kind.
        let mut radii: std::collections::HashMap<(usize, usize), (f32, f32)> =
            std::collections::HashMap::new();
        let now = self.clock.last();
        let counting = self.counted_at != now;
        self.counted_at = now;
        for particle in &mut self.particles {
            let Some(effect) = effects.get(particle.effect) else {
                continue;
            };
            let def = &effect.def.particles[particle.def];
            let (center, direction, _) = particle.posed(bones);
            let radius = def.radius_scale(particle.age, particle.lifespan) * particle.radius;
            let diameter = pixels(center, radius);
            if diameter <= def.fade_end_size {
                if counting {
                    particle.undrawn = particle.undrawn.saturating_add(1);
                }
                continue;
            }
            particle.undrawn = 0;
            let entry = radii
                .entry((def_key(&effect.def), particle.def))
                .or_insert((0.0, 0.0));
            entry.0 += radius;
            entry.1 += 1.0;
            let mut scale = radius * 2.0 * def.sprite_scale;
            if diameter < def.minimum_size {
                scale *= def.minimum_size / diameter;
            }
            let mut fade = 1.0;
            if def.fade_in > 0.0 && particle.age < def.fade_in {
                fade = particle.age / def.fade_in;
            }
            if def.fade_out > 0.0 && particle.lifespan - particle.age < def.fade_out {
                fade *= (particle.lifespan - particle.age) / def.fade_out;
            }
            let Some(sprite) = usize::try_from(particle.sequence)
                .ok()
                .and_then(|at| def.sequences.get(at))
                .and_then(|frames| {
                    usize::try_from(particle.frame)
                        .ok()
                        .and_then(|at| frames.get(at))
                })
            else {
                continue;
            };
            let to_particle =
                unit_or_unchanged(std::array::from_fn(|axis| center[axis] - view.eye[axis]));
            let (across, up) = sprite_basis(def.orientation, direction, to_particle, view);
            // `build_sprite_compute_vertex_fade`, which only a turned sprite takes.
            if def.orientation != ParticleOrientation::ScreenFacing {
                let normal = unit_or_unchanged(cross(across, up));
                let facing = || dot(to_particle, normal).abs();
                match def.fade_mode {
                    FadeMode::None => {}
                    FadeMode::WhenPerpendicular => fade *= facing(),
                    FadeMode::WhenParallel => fade *= 1.0 - facing(),
                }
            }
            let [alpha, red, green, blue] = particle.color;
            // Held to [0, 1], as the pctl and contrail paths are: a particle
            // with final sequences lives past its lifespan, where the fade
            // out goes negative, and a negative alpha brightens double
            // multiply rather than hiding it.
            let shown_alpha = if def.blend != FramebufferBlend::AlphaBlend && !def.nonlinear_tint {
                fade
            } else {
                alpha * fade
            }
            .clamp(0.0, 1.0);
            let size = def.image_widths.get(sprite.image).copied().unwrap_or(1.0) * scale;
            let [left, right, top, bottom] = sprite.rect;
            let center_uv = [left + sprite.registration[0], top + sprite.registration[1]];
            let (sine, cosine) = particle.rotation.sin_cos();
            let corner = |u: f32, v: f32| {
                let x0 = u - center_uv[0];
                let y0 = center_uv[1] - v;
                let mut x = x0 * cosine - y0 * sine;
                let mut y = y0 * cosine + x0 * sine;
                if particle.flags & MIRROR_U != 0 {
                    x = -x;
                }
                if particle.flags & MIRROR_V != 0 {
                    y = -y;
                }
                let place: [f32; 3] = std::array::from_fn(|axis| {
                    center[axis] + (across[axis] * x + up[axis] * y) * size
                });
                [place[0], place[1], place[2], u, v]
            };
            secondaries.push(def.secondary.clone());
            quads.push(CeParticleQuad {
                effect: def_key(&effect.def),
                def: particle.def,
                blend: def.blend,
                nonlinear_tint: def.nonlinear_tint,
                sort_bias: def.sort_bias,
                secondary: None,
                image: sprite.image,
                corners: [
                    corner(left, bottom),
                    corner(right, bottom),
                    corner(left, top),
                    corner(right, top),
                ],
                color: [red, green, blue, shown_alpha],
            });
        }
        // Then each kind's second map, with what its kind's sprites average.
        let time = self.tick as f32 * STEP;
        for (quad, secondary) in quads.iter_mut().zip(&secondaries) {
            let Some(map) = secondary else {
                continue;
            };
            let (sum, count) = radii
                .get(&(quad.effect, quad.def))
                .copied()
                .unwrap_or((0.0, 0.0));
            let average = if count > 0.0 { sum / count } else { 0.0 };
            quad.secondary = Some(map.draw(time, average));
        }
        quads
    }
}

/// `effect_new` leaves an effect before its first event.
fn new_running() -> RunningEffect {
    RunningEffect {
        event: 0,
        in_event: false,
        time: 0.0,
        duration: 0.0,
        last_fraction: -1.0,
        counts: Vec::new(),
        finished: false,
        stopping: false,
        deleted: false,
        scale_a: 1.0,
        scale_b: 1.0,
        color: [1.0; 3],
    }
}

/// `global_real_rgb_grey`, which `light_particle` gives where no structure is.
const PARTICLE_GREY: f32 = 0.5;

/// The most effects particles may have made at once. The game's effect
/// array is shared with every other effect; the preview keeps its own.
const MOST_SPAWNED: usize = 128;

/// Where none of an effect's own markers stand: [`posed_on`] leaves a place
/// on no node of the skeleton where it is.
const WORLD_NODE: usize = usize::MAX / 8;

/// How a particle's update ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fate {
    Alive,
    /// `datum_delete`: gone, and nothing more.
    Deleted,
    /// `particle_die`: gone, making its death effect.
    Died,
}

/// `particle_effect_new` for an effect: `effect_new_unattached_from_markers`
/// with two markers where the particle is, `velocity` along its way and
/// `gravity` straight down; a location naming neither takes the first.
fn spawn_effect(
    def: &Arc<CeEffectDef>,
    particle: &CeParticle,
    scale: f32,
    bones: Option<&[[f32; 4]]>,
) -> Option<CeEffectAt> {
    let (place, direction, velocity) = particle.posed(bones);
    let along = unit_or_unchanged(direction);
    let frame = |forward: [f32; 3]| {
        let up = unit_or_unchanged(perpendicular(forward));
        CeLocation {
            node: WORLD_NODE,
            position: place,
            axes: [forward, cross(up, forward), up],
        }
    };
    let locations = def
        .locations
        .iter()
        .map(|name| {
            vec![if name == "gravity" {
                frame([0.0, 0.0, -1.0])
            } else {
                frame(along)
            }]
        })
        .collect();
    Some(CeEffectAt {
        object: u8::MAX,
        def: def.clone(),
        spawn: Some(CeSpawn {
            scales: [scale, 0.0],
            color: [1.0; 3],
            velocity: velocity.map(|axis| axis * crate::app::model_preview::ce::ticks::STEP),
        }),
        event: None,
        primary: None,
        secondary: None,
        change_color: None,
        locations,
    })
}

/// What identifies an effect's tag among those the preview has read.
pub(crate) fn def_key(def: &Arc<CeEffectDef>) -> usize {
    Arc::as_ptr(def) as usize
}

/// Every effect tag the object's effects can come to run: their own, and
/// those their particles make when they hit something or die.
pub(crate) fn reachable_defs(effects: &[CeEffectAt]) -> Vec<Arc<CeEffectDef>> {
    let mut found: Vec<Arc<CeEffectDef>> = Vec::new();
    let mut pending: Vec<Arc<CeEffectDef>> =
        effects.iter().map(|effect| effect.def.clone()).collect();
    while let Some(def) = pending.pop() {
        if found.iter().any(|known| Arc::ptr_eq(known, &def)) {
            continue;
        }
        for particle in &def.particles {
            pending.extend(
                particle
                    .collision_effect
                    .iter()
                    .chain(&particle.death_effect)
                    .cloned(),
            );
        }
        found.push(def);
    }
    found
}

/// The frame Halo CE's effects advance to: the object's pose, the height of
/// the ground under it and the time.
#[derive(Clone, Copy)]
pub(crate) struct CeAdvanceTo<'a> {
    pub(crate) bones: Option<&'a [[f32; 4]]>,
    pub(crate) ground: f32,
    pub(crate) time: f32,
    /// The load it runs for (`ModelPreviewData::geometry_id`): another
    /// starts it again ([`SimClock`]).
    pub(crate) load: u64,
}

/// What an effect's update makes: particles and lights, and the tick, the
/// object's pose and the ground it makes them by.
pub(super) struct Made<'a> {
    pub(super) particles: &'a mut Vec<CeParticle>,
    pub(super) lights: &'a mut Vec<CeRunningLight>,
    pub(super) systems: &'a mut Vec<(usize, usize, CeRunningSystem)>,
    pub(super) system_random: &'a mut CeRandom,
    /// What is left of the particle systems' shared particles.
    pub(super) system_room: &'a mut usize,
    pub(super) ground: Ground<'a>,
    pub(super) tick: u32,
    pub(super) bones: Option<&'a [[f32; 4]]>,
    pub(super) light: Option<&'a CeParticleLight>,
    pub(super) water: Option<&'a CeWater>,
    pub(super) decals: &'a mut Vec<CeDecalRequest>,
    pub(super) decal_maker: Option<&'a CeDecalMaker>,
}

/// What makes a `decal` part's decals where it asks (`decal_new` with `a5`
/// 0, MCC tag_test `0x5209D0`): given the request (in the object's space)
/// and the effects' random seed, which the decal draws from and leaves where
/// it ends (`decal_new_from_collision`'s `local_random_range`s on
/// `get_global_local_random_seed_address`, the stream the effect parts draw
/// from), the decal's meshes in the world.
#[derive(Clone)]
pub(crate) struct CeDecalMaker(pub(crate) Arc<dyn Fn(&CeDecalRequest, &mut u32) -> Vec<blam_sim::structures::structure_runtime_decals_halo1::Halo1DecalMesh> + Send + Sync>);

impl std::fmt::Debug for CeDecalMaker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CeDecalMaker")
    }
}

/// A decal an effect's `decal` part asks for (`sub_524E40` →
/// `decal_new`): from `start` along `vector` (both in the object's space),
/// the definition's radius times `radius_modifier`, at tick `tick`.
#[derive(Debug, Clone)]
pub(crate) struct CeDecalRequest {
    pub(crate) definition: String,
    pub(crate) start: [f32; 3],
    pub(crate) vector: [f32; 3],
    pub(crate) radius_modifier: f32,
    pub(crate) tick: u32,
    /// What the field's [`CeDecalMaker`] made of it, when made (in the world).
    pub(crate) made: Option<Arc<Vec<blam_sim::structures::structure_runtime_decals_halo1::Halo1DecalMesh>>>,
}

/// `effect_generate_parts` for the parts that make decals: at every
/// instance of the location the part may be made at, the vector
/// `effect_random_translational_velocity` (`sub_5272C0`) gives along the
/// location's forward (or straight down), then the radius modifier
/// (`real_random_range` of its bounds), as `sub_524E40`'s `deca` case
/// draws them; not the effect's own velocity.
pub(super) fn generate_decals(
    running: &RunningEffect,
    effect: &CeEffectAt,
    (decals, maker): (&mut Vec<CeDecalRequest>, Option<&CeDecalMaker>),
    (bones, water, tick, only): (Option<&[[f32; 4]]>, Option<&CeWater>, u32, usize),
    random: &mut CeRandom,
) {
    for part in effect.def.events[running.event].decals.get(only).map(std::slice::from_ref).unwrap_or_default() {
        if !part.created {
            continue;
        }
        let Some(instances) = effect.locations.get(part.location) else { continue };
        for instance in instances {
            let (point, mut forward) = posed_on(instance.node, instance.position, instance.axes[0], bones);
            if !part.create_in.allows(water, point, effect.spawn.is_some()) {
                continue;
            }
            if part.face_down {
                forward = [0.0, 0.0, -1.0];
            }
            let speed = effect_random_range(part.velocity, running, part.scales_a.velocity, part.scales_b.velocity, random);
            let mut cone = part.cone;
            if part.scales_a.cone {
                cone *= running.scale_a;
            }
            if part.scales_b.cone {
                cone *= running.scale_b;
            }
            let angle = random.next() * cone;
            let mut direction = forward;
            if angle != 0.0 {
                let (sine, cosine) = angle.sin_cos();
                direction = rotate_about_scaled_last(direction, random.direction3d(), sine, cosine);
            }
            let radius_modifier = random.range(part.radius_modifier[0], part.radius_modifier[1]);
            let mut request = CeDecalRequest {
                definition: part.definition.clone(),
                start: point,
                vector: direction.map(|axis| axis * speed),
                radius_modifier,
                tick,
                made: None,
            };
            if let Some(maker) = maker {
                request.made = Some(Arc::new((maker.0)(&request, &mut random.0)));
            }
            decals.push(request);
        }
    }
}

/// Where an effect's event puts the particle systems it makes: the list, the
/// shared random they start from and what is left of their shared
/// particles, and the object's pose and the ground they are made by.
pub(super) struct MadeSystems<'a> {
    pub(super) systems: &'a mut Vec<(usize, usize, CeRunningSystem)>,
    pub(super) system_random: &'a mut CeRandom,
    pub(super) room: &'a mut usize,
    pub(super) bones: Option<&'a [[f32; 4]]>,
    pub(super) ground: Ground<'a>,
    pub(super) light: Option<&'a CeParticleLight>,
    pub(super) water: Option<&'a CeWater>,
}

/// Whether an event's particle or part can be made for the object: violent
/// (`effect_part_allowed_by_disposition` leaves out what is for nonviolent
/// mode only) and not `space only` (never made). Air and water are
/// decided per location ([`CreateIn::allows`]).
pub(super) fn created_here(entry: TagStruct<'_>) -> bool {
    let environment = entry.read_enum_option("create in");
    let violence = entry.read_enum_option("violence mode");
    environment.as_deref() != Some("space only") && violence.as_deref() != Some("nonviolent mode only")
}

/// An event particle's or part's `create in`, by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum CreateIn {
    #[default]
    Any,
    AirOnly,
    WaterOnly,
    SpaceOnly,
}

impl CreateIn {
    pub(super) fn read(entry: TagStruct<'_>) -> Self {
        match entry.read_enum_option("create in").as_deref() {
            Some("air only") => Self::AirOnly,
            Some("water only") => Self::WaterOnly,
            Some("space only") => Self::SpaceOnly,
            _ => Self::Any,
        }
    }

    /// Whether it is made at `point` (the location's origin): the effect
    /// part and particle loops (MCC tag_test `sub_526210`, `sub_525640`)
    /// ask `scenario_location_underwater` (`0x8719D0`) with the effect's own
    /// location (`a1 + 16`: its object's, for an effect an object holds;
    /// where it was made, for one a particle spawned) for `air only` (not
    /// under water) and `water only` (under water). With no water sampler
    /// (an object preview) nothing is under water.
    pub(super) fn allows(self, water: Option<&CeWater>, point: [f32; 3], spawned: bool) -> bool {
        let under = || water.is_some_and(|water| if spawned { (water.underwater)(point) } else { (water.located)(point) });
        match self {
            Self::Any => true,
            Self::AirOnly => !under(),
            Self::WaterOnly => under(),
            Self::SpaceOnly => false,
        }
    }
}

/// A level's water for points of the object's space: `underwater`
/// (`scenario_location_underwater`: the point's fog region's fog is water)
/// and `current` (`scenario_get_current`'s answer, which `point_physics_update`
/// reports as being in water: the same, for a region with a weather palette
/// entry).
#[derive(Clone)]
pub(crate) struct CeWater {
    pub(crate) underwater: Arc<dyn Fn([f32; 3]) -> bool + Send + Sync>,
    /// `underwater` asked with the object's own location (its cluster) for
    /// the point: an effect the object holds is located where the object is.
    pub(crate) located: Arc<dyn Fn([f32; 3]) -> bool + Send + Sync>,
    pub(crate) current: Arc<dyn Fn([f32; 3]) -> bool + Send + Sync>,
}

impl std::fmt::Debug for CeWater {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CeWater")
    }
}

/// `effect_generate_parts`, for the parts that make lights: one at every
/// instance of the location, of the parts [`created_here`].
pub(super) fn generate_parts(
    index: usize,
    running: &RunningEffect,
    effect: &CeEffectAt,
    lights: &mut Vec<CeRunningLight>,
    (tick, only): (u32, usize),
    (bones, water): (Option<&[[f32; 4]]>, Option<&CeWater>),
) {
    for part in effect.def.events[running.event].lights.get(only).map(std::slice::from_ref).unwrap_or_default() {
        if !part.created {
            continue;
        }
        let Some(instances) = effect.locations.get(part.location) else {
            continue;
        };
        // The type-specific scale.
        let mut scale = 1.0;
        if part.scales_a.type_specific {
            scale = running.scale_a;
        }
        if part.scales_b.type_specific {
            scale *= running.scale_b;
        }
        for instance in instances {
            if !part.create_in.allows(water, posed_on(instance.node, instance.position, instance.axes[0], bones).0, effect.spawn.is_some()) {
                continue;
            }
            lights.push(CeRunningLight {
                effect: index,
                def: part.light,
                node: instance.node,
                position: instance.position,
                forward: instance.axes[0],
                born: tick,
                scale,
            });
        }
    }
}

/// `effect_real_random_range`, with a range's pair from each scale.
fn effect_random_range(
    value: [f32; 2],
    running: &RunningEffect,
    a: [bool; 2],
    b: [bool; 2],
    random: &mut CeRandom,
) -> f32 {
    let [lower, delta] = scaled(value, running, a, b);
    random.range(0.0, delta) + lower
}

/// `effect_generate_parts` for the parts that make particle systems:
/// `particle_system_new_unattached` at every instance of the location,
/// going by `effect_random_translational_velocity` along the location's
/// forward (or straight down), tinted by the effect's color.
pub(super) fn generate_systems(
    index: usize,
    running: &RunningEffect,
    effect: &CeEffectAt,
    (made, only): (MadeSystems<'_>, usize),
    random: &mut CeRandom,
) {
    let MadeSystems {
        systems,
        system_random,
        room,
        bones,
        ground,
        light,
        water,
    } = made;
    for part in effect.def.events[running.event].systems.get(only).map(std::slice::from_ref).unwrap_or_default() {
        if !part.created {
            continue;
        }
        let (Some(instances), Some(def)) = (
            effect.locations.get(part.location),
            effect.def.systems.get(part.system),
        ) else {
            continue;
        };
        let mut scale = 1.0;
        if part.scales_a.type_specific {
            scale = running.scale_a;
        }
        if part.scales_b.type_specific {
            scale *= running.scale_b;
        }
        for instance in instances {
            let (point, mut forward) =
                posed_on(instance.node, instance.position, instance.axes[0], bones);
            if !part.create_in.allows(water, point, effect.spawn.is_some()) {
                continue;
            }
            if part.face_down {
                forward = [0.0, 0.0, -1.0];
            }
            let speed = effect_random_range(
                part.velocity,
                running,
                part.scales_a.velocity,
                part.scales_b.velocity,
                random,
            );
            let mut cone = part.cone;
            if part.scales_a.cone {
                cone *= running.scale_a;
            }
            if part.scales_b.cone {
                cone *= running.scale_b;
            }
            let angle = random.next() * cone;
            let mut direction = forward;
            if angle != 0.0 {
                let (sine, cosine) = angle.sin_cos();
                direction = rotate_about_scaled_last(direction, random.direction3d(), sine, cosine);
            }
            // Per second, as the system's own speed is: the spawn's is per tick.
            let inherited = effect
                .spawn
                .map_or([0.0; 3], |spawn| spawn.velocity_per_second());
            let velocity: [f32; 3] =
                std::array::from_fn(|axis| direction[axis] * speed + inherited[axis]);
            let [red, green, blue] = running.color;
            let start = UnattachedStart {
                position: point,
                velocity,
                color: [1.0, red, green, blue],
                scale,
            };
            // `particle_system_new` (`0x529D90`) lights it where it starts.
            let (lighting, _) = CeParticleLight::at(light, start.position);
            let made = new_unattached(def, start, ground, lighting, system_random, room);
            systems.push((index, part.system, made));
        }
    }
}

/// `effect_generate_particles`.
pub(super) fn generate_particles(
    index: usize,
    running: &mut RunningEffect,
    effect: &CeEffectAt,
    particles: &mut Vec<CeParticle>,
    random: &mut CeRandom,
    bones: Option<&[[f32; 4]]>,
    light: Option<&CeParticleLight>,
    water: Option<&CeWater>,
) {
    let def = &effect.def;
    let fraction = if running.duration <= 0.0 {
        1.0
    } else {
        running.time / running.duration
    };
    let event = &def.events[running.event];
    'entries: for (at, entry) in event.particles.iter().enumerate() {
        let count = running.counts.get(at).copied().unwrap_or(0.0);
        let due = (integral(entry.distribution, fraction) * count) as i32
            - (integral(entry.distribution, running.last_fraction) * count) as i32;
        if due <= 0 || entry.first_person_only || !entry.created {
            continue;
        }
        let Some(instances) = effect.locations.get(entry.location) else {
            continue;
        };
        let particle_def = &def.particles[entry.def];
        for location in instances {
            if !entry.create_in.allows(water, posed_on(location.node, location.position, location.axes[0], bones).0, effect.spawn.is_some()) {
                continue;
            }
            for _ in 0..due {
                // A full pool refuses the rest, but the fraction still moves
                // on below, or what it refused would all come out at once
                // when room frees up.
                if particles.len() >= MOST_PARTICLES {
                    break 'entries;
                }
                let [lower, delta] = scaled(
                    entry.distribution_radius,
                    running,
                    entry.scales_a.distribution_radius,
                    entry.scales_b.distribution_radius,
                );
                let distance = random.range(0.0, delta) + lower;
                let spread = random.direction3d();
                let offset = turn_by_location(location, entry.offset);
                let local: [f32; 3] = std::array::from_fn(|axis| {
                    location.position[axis] + spread[axis] * distance + offset[axis]
                });
                // `effect_random_translational_velocity`.
                let [lower, delta] = scaled(
                    entry.velocity,
                    running,
                    entry.scales_a.velocity,
                    entry.scales_b.velocity,
                );
                let speed = random.range(0.0, delta) + lower;
                let mut cone = entry.cone;
                if entry.scales_a.cone {
                    cone *= running.scale_a;
                }
                if entry.scales_b.cone {
                    cone *= running.scale_b;
                }
                let mut direction = entry.direction;
                let angle = random.next() * cone;
                if angle != 0.0 {
                    let axis = random.direction3d();
                    let (sine, cosine) = angle.sin_cos();
                    direction = rotate_about_scaled_last(direction, axis, sine, cosine);
                }
                let direction = turn_by_location(location, direction);
                // Each particle goes with the effect too, which moves per tick.
                let inherited = effect
                    .spawn
                    .map_or([0.0; 3], |spawn| spawn.velocity_per_second());
                let velocity: [f32; 3] =
                    std::array::from_fn(|axis| direction[axis] * speed + inherited[axis]);
                let attached = entry.flags.stay_attached;
                let (place, direction, velocity) = if attached {
                    (local, direction, velocity)
                } else {
                    let (place, direction) = posed_on(location.node, local, direction, bones);
                    let (_, velocity) = posed_on(location.node, [0.0; 3], velocity, bones);
                    (place, direction, velocity)
                };
                let [lower, delta] = scaled(
                    entry.radius,
                    running,
                    entry.scales_a.radius,
                    entry.scales_b.radius,
                );
                let radius = random.range(0.0, delta) + lower;
                let [lower, delta] = scaled(
                    entry.angular_velocity,
                    running,
                    entry.scales_a.angular_velocity,
                    entry.scales_b.angular_velocity,
                );
                let angular_velocity = random.range(0.0, delta) + lower;
                let rotation = if entry.flags.random_initial_angle {
                    random.range(0.0, std::f32::consts::TAU)
                } else {
                    0.0
                };
                let mix = if entry.scales_a.tint || entry.scales_b.tint {
                    let mut mix = 1.0;
                    if entry.scales_a.tint {
                        mix = running.scale_a;
                    }
                    if entry.scales_b.tint {
                        mix *= running.scale_b;
                    }
                    mix
                } else {
                    random.next()
                };
                let [low, high] = entry.tint;
                let rgb = rgb_colors_interpolate(
                    entry.flags.tint_interpolation,
                    [low[0], low[1], low[2]],
                    [high[0], high[1], high[2]],
                    mix,
                );
                let tinted = if entry.flags.tint_from_object {
                    std::array::from_fn(|channel| rgb[channel] * running.color[channel])
                } else {
                    rgb
                };
                // `particle_new` (`0x52BE40`): unless it is self-illuminated
                // and not tinted from the diffuse texture, `light_particle`
                // at its point (grey with no structure under it, as in a
                // preview) gives the light it takes unless self-illuminated,
                // and the diffuse colour it takes with `tint from diffuse
                // texture`.
                let mut tinted = tinted;
                if !particle_def.flags.self_illuminated || particle_def.flags.tint_from_diffuse {
                    let world = if attached { posed_on(location.node, local, direction, bones).0 } else { place };
                    let (light, diffuse) = CeParticleLight::at(light, world);
                    if !particle_def.flags.self_illuminated {
                        tinted = std::array::from_fn(|channel| tinted[channel] * light[channel]);
                    }
                    if particle_def.flags.tint_from_diffuse {
                        tinted = std::array::from_fn(|channel| tinted[channel] * diffuse[channel]);
                    }
                }
                let alpha = (1.0 - mix) * low[3] + high[3] * mix;
                let mut lifespan = random.range(particle_def.lifespan[0], particle_def.lifespan[1]);
                if lifespan <= 0.0 {
                    lifespan = 0.0001;
                }
                let frame_span = if particle_def.animation_rate[1] == 0.0 {
                    f32::MAX
                } else {
                    1.0 / random.range(
                        particle_def.animation_rate[0],
                        particle_def.animation_rate[1],
                    )
                };
                let mut flags = 0;
                if particle_def.flags.can_animate_backwards && random.bits() & 1 != 0 {
                    flags |= BACKWARDS;
                }
                if particle_def.flags.random_horizontal_mirror && random.bits() & 4 != 0 {
                    flags |= MIRROR_U;
                }
                if particle_def.flags.random_vertical_mirror && random.bits() & 8 != 0 {
                    flags |= MIRROR_V;
                }
                let mut particle = CeParticle {
                    effect: index,
                    def: entry.def,
                    node: attached.then_some(location.node),
                    place,
                    direction,
                    velocity,
                    age: 0.0,
                    lifespan,
                    frame_time: -1.0,
                    frame_span,
                    sequence: -1,
                    frame: -1,
                    phase: 0,
                    rotation,
                    angular_velocity,
                    radius,
                    color: [alpha, tinted[0], tinted[1], tinted[2]],
                    flags,
                    undrawn: 0,
                };
                if next_sequence(&mut particle, particle_def, random) {
                    let count = particle_def.sprites_in(particle.sequence) as i32;
                    particle.frame = if particle_def.flags.starts_on_random_frame {
                        let step = if particle.flags & BACKWARDS == 0 {
                            -1
                        } else {
                            1
                        };
                        step + (random.next() * count as f32) as i32
                    } else if particle.flags & BACKWARDS != 0 {
                        count
                    } else {
                        -1
                    };
                    particles.push(particle);
                }
            }
        }
    }
    running.last_fraction = fraction;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn particle(node: Option<usize>) -> CeParticle {
        CeParticle {
            effect: 0,
            def: 0,
            node,
            place: [1.0, 0.0, 0.0],
            direction: [1.0, 0.0, 0.0],
            velocity: [0.0, 2.0, 0.0],
            age: 0.0,
            lifespan: 1.0,
            frame_time: 0.0,
            frame_span: 0.0,
            sequence: 0,
            frame: 0,
            phase: 0,
            rotation: 0.0,
            angular_velocity: 0.0,
            radius: 1.0,
            color: [1.0; 4],
            flags: 0,
            undrawn: 0,
        }
    }

    /// A particle that stays attached to its marker keeps its place,
    /// direction and velocity in its node's space and is posed where it is
    /// drawn; what it makes when it hits something or dies starts there too,
    /// not where its marker sits in the rest pose.
    #[test]
    fn an_attached_particle_makes_its_effects_where_it_is_drawn() {
        // Node 0 turned a quarter about z (x to y) and moved 10 up.
        let bones = [
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 10.0],
        ];
        let (place, direction, velocity) = particle(Some(0)).posed(Some(&bones));
        assert_eq!(place, [0.0, 1.0, 10.0]);
        assert_eq!(direction, [0.0, 1.0, 0.0]);
        assert_eq!(velocity, [-2.0, 0.0, 0.0], "a velocity turns, never moves");
        // One let go into the world is where it is.
        let free = particle(None).posed(Some(&bones));
        assert_eq!(free, ([1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0]));
    }
}
