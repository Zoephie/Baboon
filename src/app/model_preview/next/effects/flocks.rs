//! Flocks as creatures to place.
//!
//! At BSP activation each scenario `flocks[]` element on an active BSP that
//! is not `not initially created` gets a flock, which spawns its `boid
//! creature` inside a source's radius (Ares `ai/ai_flocks.cpp:1350, 897`).
//! B-8's `games::halo3::effects::flock_boids` gives the settled flock of a
//! still view, seeded (the spawn's own draws were not read). A boid is a
//! creature object: this turns each into the placement a game's object path
//! draws (the creature tag and its world matrix, as `placement_transform`
//! builds one from yaw, pitch and scale, no roll), so the game frame places
//! it with its other objects.

use blam_sim::render::render_objects_static_lighting::euler_basis;
use blam_sim::scenario::scenario_constants::BspMask;
use blam_sim::tag_files::TagRef;
use blam_tags::math::RealEulerAngles3d;

use crate::app::model_preview::next::games::halo3::effects::{BoidSpawn, Flock, flock_boids};
use crate::app::model_preview::next::games::halo3::objects::frame;

/// A boid placed as a creature.
#[derive(Debug, Clone, PartialEq)]
pub struct FlockCreature {
    /// Its flock's index in the scenario's `flocks`.
    pub flock: usize,
    pub creature: TagRef,
    /// The creature's world matrix (column major: forward, left, up at its
    /// scale, then its position).
    pub transform: [f32; 12],
}

/// `boids` as creatures to place.
pub fn flock_creatures(boids: &[BoidSpawn]) -> Vec<FlockCreature> {
    boids
        .iter()
        .map(|boid| {
            let rotation = RealEulerAngles3d { yaw: boid.yaw, pitch: boid.pitch, roll: 0.0 };
            FlockCreature { flock: boid.flock, creature: boid.creature.clone(), transform: frame(euler_basis(rotation), boid.position, boid.scale) }
        })
        .collect()
}

/// The settled flocks of `active` BSPs as creatures, seeded by `seed`: the
/// same seed, the same flocks.
pub fn settled_flock_creatures(flocks: &[Flock], active: BspMask, seed: u64) -> Vec<FlockCreature> {
    flock_creatures(&flock_boids(flocks, active, seed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::games::halo3::effects::FlockSource;

    /// A creature stands at its boid, facing its source's yaw at its scale;
    /// the same seed places the same creatures and another seed others.
    #[test]
    fn boids_become_creatures_facing_their_source() {
        let source = FlockSource { position: [10.0, 0.0, 5.0], yaw_pitch: [90.0, 0.0], radius: 3.0, weight: 1.0 };
        let flock = Flock {
            name: "gulls".into(),
            bsp: Some(0),
            sources: vec![source],
            creature: Some(TagRef { group: "creature".into(), path: "objects\\creatures\\gull".into() }),
            boid_count: (2, 6),
            scale: (0.5, 0.5),
            ..Flock::default()
        };
        let creatures = settled_flock_creatures(std::slice::from_ref(&flock), BspMask::single(0), 3);
        assert_eq!(creatures.len(), 6);
        for creature in &creatures {
            let t = creature.transform;
            let forward = [t[0], t[1], t[2]];
            // Yaw 90°: forward along +y, at scale 0.5.
            assert!(forward[0].abs() < 1e-5 && (forward[1] - 0.5).abs() < 1e-5 && forward[2].abs() < 1e-5, "{forward:?}");
            let offset: f32 = (0..3).map(|k| (t[9 + k] - source.position[k]).powi(2)).sum::<f32>().sqrt();
            assert!(offset <= 3.0 + 1e-4, "inside the source");
            assert_eq!(creature.creature.group, "creature");
        }
        assert_eq!(creatures, settled_flock_creatures(std::slice::from_ref(&flock), BspMask::single(0), 3));
        assert_ne!(creatures, settled_flock_creatures(std::slice::from_ref(&flock), BspMask::single(0), 4));
        assert!(settled_flock_creatures(&[flock], BspMask::single(1), 3).is_empty(), "a flock on an inactive BSP places none");
    }
}
