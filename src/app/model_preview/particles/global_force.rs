//! Halo 4's `global force` movement and an emitter's attractors and
//! repulsors (H4-FX-2).
//!
//! An emitter's `particle attractor/repulsor` block holds its own global
//! forces (`ParticleEmitterGlobalForce`: an `EffectGlobalForceDefinition`, an
//! offset and a cylinder's direction). `ChooseForces` (MCC Sapien
//! 0x1406D92E0, X `EffectGlobalForceInstance::ChooseForces` 0x831F86B8) takes
//! up to four: the emitter's own first, placed by
//! `GetWorldToParticleSpaceMatrix` (Sapien 0x140A5D300: the emitter's matrix
//! for a world system, none for a local one), at scale 1, then the nearest
//! live `EffectGlobalForceInstance`s, which only object attachments of type
//! `egfd` create (`NewAttached`, from `attachments_new`/`attachments_update`;
//! the kit has no `effect_global_force` tag, so none).
//!
//! What moves a particle depends on where it is updated:
//!
//! - **On the processor** (`UpdateParticlesGlobalForce`, Sapien
//!   0x1406DBAE0): for each force, the particle's offset from it (less its
//!   part along a cylinder's direction), and past 1e-4 its unit times
//!   `scale × strength × falloff(d) × parameter 0 × dt` is added to the
//!   velocity, where `falloff(d) = 1 / max(1 − d, 0.5)²` (Sapien
//!   0x1406D9730, `EvaluateFalloff`): the sphere's falloff distances are not
//!   read here.
//! - **On the card** (`particle_update.fx` `ApplyGlobalForces`, its constants
//!   from Sapien 0x1406D9B50 when the controller exists and the emitter has
//!   forces, Sapien 0x140C63090): `w = parameter 0 (the emitter's) × scale ×
//!   strength`; a sphere's multiplier is `saturate((end − d) / (end −
//!   begin))`, a cylinder's 1; then divided by `max(d, 1 − d)²`; the velocity
//!   gains `unit × w × multiplier × dt`, after the turbulence and before the
//!   self-acceleration.

use super::property::{ParticleProperty, ParticleState};
use super::rules::movement_parameter;
use super::seeds::SeedAllocator;
use crate::app::model_preview::common::fields::{elements, has_flag};
use crate::app::model_preview::load::TagReader;
use blam_tags::TagStruct;

/// One of an emitter's own forces, as its tag holds it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct EmitterForce {
    pub(super) cylinder: bool,
    pub(super) strength: f32,
    pub(super) falloff_begin: f32,
    pub(super) falloff_end: f32,
    pub(super) offset: [f32; 3],
    pub(super) direction: [f32; 3],
}

/// A force placed in the particles' space for a step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct PlacedForce {
    pub(super) position: [f32; 3],
    /// A cylinder's unit direction.
    pub(super) direction: [f32; 3],
    pub(super) force: EmitterForce,
}

/// An emitter's `global force` movement and its own forces.
#[derive(Debug)]
pub(in crate::app::model_preview) struct ParticleGlobalForce {
    /// Parameter 0, the force's multiplier.
    pub(super) parameter: ParticleProperty,
    pub(super) forces: Vec<EmitterForce>,
}

/// Its `global force` movement, when its flags name one, with the
/// emitter's own forces (none moves nothing: the kit's levels have no
/// `EffectGlobalForceInstance`s).
pub(super) fn read_global_force(
    reader: &TagReader,
    emitter: TagStruct<'_>,
    flagged: impl Fn(&str) -> bool,
    seeds: &mut SeedAllocator,
) -> Option<ParticleGlobalForce> {
    let movement = emitter.descend("particle movement").filter(|_| flagged("global force"))?;
    let forces: Vec<EmitterForce> = elements(emitter, "particle attractor/repulsor")
        .into_iter()
        .map(|element| {
            let force = element.descend("global force");
            let real = |name: &str| force.and_then(|force| force.read_real(name)).unwrap_or(0.0);
            let vector = |name: &str| {
                let v = element.read_vec3(name);
                [v.i, v.j, v.k]
            };
            EmitterForce {
                cylinder: force.is_some_and(|force| has_flag(force, "flags", "is infinitely long cylinder")),
                strength: real("force strength"),
                falloff_begin: real("sphere falloff begin"),
                falloff_end: real("sphere falloff end"),
                offset: vector("offset"),
                direction: vector("direction (for cylinder forces)"),
            }
        })
        .collect();
    let parameter = movement_parameter(reader, movement, "global force", 0, seeds)?;
    Some(ParticleGlobalForce { parameter, forces })
}

impl ParticleGlobalForce {
    /// Its forces placed by the emitter's frame (`at`, `axes` rows; a local
    /// system passes none: the offsets stand as they are), the direction
    /// made a unit (forward when it has none).
    pub(super) fn placed(&self, frame: Option<([f32; 3], [[f32; 3]; 3])>) -> Vec<PlacedForce> {
        self.forces
            .iter()
            .take(4)
            .map(|force| {
                let (position, direction) = match frame {
                    Some((at, axes)) => {
                        let turn = |v: [f32; 3]| -> [f32; 3] { std::array::from_fn(|k| (0..3).map(|row| axes[row][k] * v[row]).sum()) };
                        let turned = turn(force.offset);
                        (std::array::from_fn(|k| at[k] + turned[k]), turn(force.direction))
                    }
                    None => (force.offset, force.direction),
                };
                let length = direction.iter().map(|x| x * x).sum::<f32>().sqrt();
                let direction = if length > 1e-4 { direction.map(|x| x / length) } else { [1.0, 0.0, 0.0] };
                PlacedForce { position, direction, force: *force }
            })
            .collect()
    }
}

/// The offset of `position` from `force`, less its part along a cylinder.
fn away(force: &PlacedForce, position: [f32; 3]) -> [f32; 3] {
    let d: [f32; 3] = std::array::from_fn(|k| position[k] - force.position[k]);
    if !force.force.cylinder {
        return d;
    }
    let along: f32 = (0..3).map(|k| d[k] * force.direction[k]).sum();
    std::array::from_fn(|k| d[k] - along * force.direction[k])
}

/// `UpdateParticlesGlobalForce`'s change to a processor particle's velocity
/// over `dt`, `parameter` its parameter 0 (module doc).
pub(super) fn processor_push(forces: &[PlacedForce], position: [f32; 3], parameter: f32, dt: f32) -> [f32; 3] {
    let mut push = [0.0; 3];
    for force in forces {
        let d = away(force, position);
        let length = d.iter().map(|x| x * x).sum::<f32>().sqrt();
        if length < 1e-4 {
            continue;
        }
        let falloff = 1.0 / (1.0 - length).max(0.5).powi(2);
        let amount = force.force.strength * (falloff * parameter) * dt;
        for k in 0..3 {
            push[k] += d[k] / length * amount;
        }
    }
    push
}

/// `ApplyGlobalForces`' change to a card particle's velocity over `dt`,
/// `parameter` the emitter's parameter 0 (module doc).
pub(super) fn card_push(forces: &[PlacedForce], position: [f32; 3], parameter: f32, dt: f32) -> [f32; 3] {
    let mut push = [0.0; 3];
    for force in forces {
        let d = away(force, position);
        let length = d.iter().map(|x| x * x).sum::<f32>().sqrt();
        let mut multiplier = if force.force.cylinder {
            1.0
        } else {
            // HLSL's saturate of a quotient by a range of 0: +inf to 1,
            // -inf and NaN to 0.
            let range = force.force.falloff_end - force.force.falloff_begin;
            let q = (force.force.falloff_end - length) / range;
            if q.is_nan() { 0.0 } else { q.clamp(0.0, 1.0) }
        };
        if length <= 0.0 {
            continue;
        }
        let radius = length.max(0.5 + (0.5 - length));
        multiplier /= radius * radius;
        let w = parameter * force.force.strength;
        for k in 0..3 {
            push[k] += d[k] / length * w * multiplier * dt;
        }
    }
    push
}

impl ParticleGlobalForce {
    /// Parameter 0 at `state`.
    pub(super) fn parameter_at(&self, state: &ParticleState) -> f32 {
        self.parameter.scalar(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sphere(strength: f32, begin: f32, end: f32) -> EmitterForce {
        EmitterForce { cylinder: false, strength, falloff_begin: begin, falloff_end: end, offset: [0.0; 3], direction: [0.0; 3] }
    }

    fn placed(force: EmitterForce, position: [f32; 3]) -> PlacedForce {
        PlacedForce { position, direction: [0.0, 0.0, 1.0], force }
    }

    /// The processor's falloff: `1 / max(1 − d, 0.5)²`, so 4 from half a
    /// unit out whatever the sphere's distances; a negative strength pulls
    /// in. The control: a particle on the force is not moved.
    #[test]
    fn processor_forces_follow_the_games_falloff() {
        let force = [placed(sphere(-0.05, 0.0, 10.0), [0.0; 3])];
        let far = processor_push(&force, [3.0, 0.0, 0.0], 1.0, 1.0);
        assert!((far[0] - (-0.05 * 4.0)).abs() < 1e-6, "{far:?}");
        let near = processor_push(&force, [0.25, 0.0, 0.0], 1.0, 1.0);
        assert!((near[0] - (-0.05 / 0.75f32.powi(2))).abs() < 1e-6, "{near:?}");
        let beyond = processor_push(&force, [30.0, 0.0, 0.0], 1.0, 1.0);
        assert!((beyond[0] - far[0]).abs() < 1e-6, "the sphere's end is not read on the processor");
        assert_eq!(processor_push(&force, [0.0; 3], 1.0, 1.0), [0.0; 3]);
    }

    /// The card's falloff: the sphere's range, then the planet's `1 /
    /// max(d, 1 − d)²`; nothing past the sphere's end (the control: the
    /// processor still pushes there). A cylinder ignores the part along its
    /// axis.
    #[test]
    fn card_forces_fall_off_over_the_sphere() {
        let force = [placed(sphere(2.0, 0.0, 10.0), [0.0; 3])];
        let at = card_push(&force, [5.0, 0.0, 0.0], 1.0, 1.0);
        assert!((at[0] - 2.0 * 0.5 / 25.0).abs() < 1e-6, "{at:?}");
        assert_eq!(card_push(&force, [12.0, 0.0, 0.0], 1.0, 1.0), [0.0; 3]);
        assert!(processor_push(&force, [12.0, 0.0, 0.0], 1.0, 1.0)[0] > 0.0);
        let cylinder = [placed(EmitterForce { cylinder: true, ..sphere(1.0, 0.0, 0.0) }, [0.0; 3])];
        let side = card_push(&cylinder, [2.0, 0.0, 7.0], 1.0, 1.0);
        assert!(side[2].abs() < 1e-6 && (side[0] - 0.25).abs() < 1e-6, "{side:?}");
    }

    /// A world system's forces stand at the emitter's frame plus their
    /// turned offset; a local one's at the offset (the control).
    #[test]
    fn forces_stand_at_the_emitters_frame() {
        let movement = ParticleGlobalForce { parameter: ParticleProperty::fixed(1.0).expect("a constant"), forces: vec![EmitterForce { offset: [1.0, 0.0, 0.0], ..sphere(1.0, 0.0, 1.0) }] };
        let turned = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
        let world = movement.placed(Some(([10.0, 0.0, 0.0], turned)));
        assert_eq!(world[0].position, [10.0, 1.0, 0.0]);
        assert_eq!(movement.placed(None)[0].position, [1.0, 0.0, 0.0]);
    }
}
