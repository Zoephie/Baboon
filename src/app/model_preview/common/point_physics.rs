//! A `point_physics` tag as its postprocess leaves it: what CE's particles
//! and flags, and every game's antennas, move by.

use blam_tags::TagFile;

use super::fields::has_flag;

/// `physics_constants_reset`: gravity, and air in a level without water.
pub(in crate::app::model_preview) const GRAVITY: f32 = 4.171_259_4;

pub(in crate::app::model_preview) const AIR_MASS_OVER_RADIUS_CUBED: f32 = 0.0011 * MASS_OF_DENSITY;

/// What `point_physics` postprocess (`sub_525660`) makes of a density.
pub(in crate::app::model_preview) const MASS_OF_DENSITY: f32 = 0.001 * 4.188_790_3 * 28_316_846.0;

/// What a point lands on: a flat floor at `height` (an object preview), or
/// a level's structure where `surface` is given.
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct Ground<'a> {
    pub(in crate::app::model_preview) height: f32,
    pub(in crate::app::model_preview) surface: Option<&'a dyn crate::app::model_preview::particles::ParticleSurface>,
    /// Whether a point is in water (`scenario_get_current`'s answer), where
    /// a level gives it; else always air.
    pub(in crate::app::model_preview) water: Option<&'a (dyn Fn([f32; 3]) -> bool + Send + Sync)>,
}

/// A `point_physics`, as its postprocess leaves it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PointPhysics {
    pub(in crate::app::model_preview) mass_over_radius_cubed: f32,
    pub(in crate::app::model_preview) air_buoyancy: f32,
    pub(in crate::app::model_preview) air_friction: f32,
    pub(in crate::app::model_preview) surface_friction: f32,
    pub(in crate::app::model_preview) elasticity: f32,
    pub(in crate::app::model_preview) collides_with_structure: bool,
}

impl PointPhysics {
    pub(in crate::app::model_preview) fn read(tag: &TagFile) -> Self {
        let root = tag.root();
        let real = |name: &str| root.read_real(name).unwrap_or(0.0);
        let set = |option: &str| has_flag(root, "flags", option);
        Self::new(
            real("density"),
            set("no gravity"),
            set("collides with structures"),
            real("air friction"),
            real("surface friction"),
            real("elasticity"),
        )
    }

    /// What the postprocess makes of a tag's `density`, its `flags`' `no
    /// gravity` and `collides with structures`, `air friction`, `surface
    /// friction` and `elasticity`.
    pub(in crate::app::model_preview) fn new(
        density: f32,
        no_gravity: bool,
        collides_with_structure: bool,
        air_friction: f32,
        surface_friction: f32,
        elasticity: f32,
    ) -> Self {
        Self {
            mass_over_radius_cubed: density * MASS_OF_DENSITY,
            air_buoyancy: if no_gravity {
                0.0
            } else {
                1.0 - 2.0 * density / (density + 0.0011)
            },
            air_friction: air_friction * 10_000.0,
            surface_friction,
            elasticity,
            collides_with_structure,
        }
    }

    pub(in crate::app::model_preview) fn mass(&self, radius: f32) -> f32 {
        self.mass_over_radius_cubed * radius * radius * radius
    }

    /// `point_physics_definition_interpolate`: the runtime values from one to
    /// the other by `t`; the flags stay the first's.
    pub(in crate::app::model_preview) fn lerp(&self, other: &Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a * (1.0 - t) + b * t;
        Self {
            mass_over_radius_cubed: mix(self.mass_over_radius_cubed, other.mass_over_radius_cubed),
            air_buoyancy: mix(self.air_buoyancy, other.air_buoyancy),
            air_friction: mix(self.air_friction, other.air_friction),
            surface_friction: mix(self.surface_friction, other.surface_friction),
            elasticity: mix(self.elasticity, other.elasticity),
            collides_with_structure: self.collides_with_structure,
        }
    }

    /// The air friction tool leaves, scaled by 10000.
    pub(in crate::app::model_preview) fn air_friction(&self) -> f32 {
        self.air_friction
    }

    /// `point_physics_update` with a force on the point, which first moves its
    /// velocity by the force over the mass of it and the air it displaces.
    pub(in crate::app::model_preview) fn step_with_force(
        &self,
        place: &mut [f32; 3],
        velocity: &mut [f32; 3],
        force: [f32; 3],
        radius: f32,
        ground: f32,
        dt: f32,
    ) -> bool {
        if dt == 0.0 {
            return false;
        }
        let bulk =
            (AIR_MASS_OVER_RADIUS_CUBED + self.mass_over_radius_cubed) * radius * radius * radius;
        if bulk != 0.0 {
            for (velocity, force) in velocity.iter_mut().zip(force) {
                *velocity += force * (dt / bulk);
            }
        }
        self.step(place, velocity, radius, ground, dt)
    }

    /// `point_physics_update` (MCC tag_test `0x826150`) over `ground`: the
    /// level's structure where it has a surface (a Halo CE level), else the
    /// preview's flat floor ([`Self::step`]). Against a surface, with
    /// `structure collisions` set, each of up to three casts of what is
    /// left of the step (`collision_test_vector` with front-facing surfaces
    /// and structure: `0x21`; HCEX `_collision_test_*` bits) that hits
    /// splits the velocity on the hit's normal
    /// (`component_vectors_from_normal3d`): along it times one less the
    /// contact friction, minus the part into it times the elasticity; the
    /// point stands `min(radius, 0.005)` off the hit along the normal, and
    /// the step left shrinks by the fraction it went. True where it
    /// touched.
    pub(in crate::app::model_preview) fn step_over(
        &self,
        place: &mut [f32; 3],
        velocity: &mut [f32; 3],
        radius: f32,
        ground: Ground<'_>,
        dt: f32,
    ) -> bool {
        self.step_touching(place, velocity, radius, ground, dt).is_some()
    }

    /// [`Self::step_over`], giving the world `z` of the last surface's
    /// normal it touched (1 for the flat floor): `particles_update` takes
    /// a particle as resting only on one above 0.8 (MCC tag_test
    /// `0x52C850`).
    pub(in crate::app::model_preview) fn step_touching(
        &self,
        place: &mut [f32; 3],
        velocity: &mut [f32; 3],
        radius: f32,
        ground: Ground<'_>,
        dt: f32,
    ) -> Option<f32> {
        let Some(surface) = ground.surface else {
            return self.step(place, velocity, radius, ground.height, dt).then_some(1.0);
        };
        self.drag(velocity, radius, dt);
        let mut left = dt;
        let mut touched = None;
        for _ in 0..3 {
            let step: [f32; 3] = std::array::from_fn(|axis| velocity[axis] * left);
            let next: [f32; 3] = std::array::from_fn(|axis| place[axis] + step[axis]);
            let hit = if self.collides_with_structure { surface.first_hit(*place, step) } else { None };
            let Some(hit) = hit else {
                *place = next;
                return touched;
            };
            touched = Some(hit.world_up);
            let length = (step[0] * step[0] + step[1] * step[1] + step[2] * step[2]).sqrt();
            let gone: f32 = (0..3).map(|axis| (hit.point[axis] - place[axis]).powi(2)).sum::<f32>().sqrt();
            let fraction = if length > 0.0 { (gone / length).clamp(0.0, 1.0) } else { 1.0 };
            let n = hit.normal;
            let into_length = velocity[0] * n[0] + velocity[1] * n[1] + velocity[2] * n[2];
            let into: [f32; 3] = n.map(|axis| axis * into_length);
            let along: [f32; 3] = std::array::from_fn(|axis| velocity[axis] - into[axis]);
            *velocity = std::array::from_fn(|axis| (1.0 - self.surface_friction) * along[axis] - self.elasticity * into[axis]);
            let off = radius.min(0.005);
            *place = std::array::from_fn(|axis| hit.point[axis] + n[axis] * off);
            left -= fraction * left;
            if left == 0.0 {
                break;
            }
        }
        touched
    }

    /// Gravity and the air's drag on `velocity` over `dt`.
    fn drag(&self, velocity: &mut [f32; 3], radius: f32, dt: f32) {
        let bulk =
            (AIR_MASS_OVER_RADIUS_CUBED + self.mass_over_radius_cubed) * radius * radius * radius;
        let drag = self.air_friction * radius * radius;
        velocity[2] += GRAVITY * self.air_buoyancy * dt;
        let slowing = if bulk != 0.0 {
            (dt / bulk * drag).clamp(0.0, 1.0)
        } else if drag != 0.0 {
            1.0
        } else {
            0.0
        };
        for component in velocity.iter_mut() {
            *component -= *component * slowing;
        }
    }

    /// `point_physics_update` in still air over a flat floor at `ground`: true
    /// where it touched it, the only structure a preview has.
    pub(in crate::app::model_preview) fn step(
        &self,
        place: &mut [f32; 3],
        velocity: &mut [f32; 3],
        radius: f32,
        ground: f32,
        dt: f32,
    ) -> bool {
        self.drag(velocity, radius, dt);
        let mut left = dt;
        let mut touched = false;
        for _ in 0..3 {
            let next: [f32; 3] = std::array::from_fn(|axis| place[axis] + velocity[axis] * left);
            if !self.collides_with_structure || next[2] >= ground || velocity[2] >= 0.0 {
                *place = next;
                return touched;
            }
            touched = true;
            let t = ((place[2] - ground) / (place[2] - next[2])).clamp(0.0, 1.0);
            let hit: [f32; 3] =
                std::array::from_fn(|axis| place[axis] + (next[axis] - place[axis]) * t);
            // `component_vectors_from_normal3d`: along the floor, and into it.
            let into = velocity[2];
            velocity[0] *= 1.0 - self.surface_friction;
            velocity[1] *= 1.0 - self.surface_friction;
            velocity[2] = -into * self.elasticity;
            *place = [hit[0], hit[1], hit[2] + radius.min(0.005)];
            left -= t * left;
            if left == 0.0 {
                break;
            }
        }
        touched
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_on_the_floor_bounces_by_its_elasticity() {
        let physics = PointPhysics {
            mass_over_radius_cubed: 1.0,
            air_buoyancy: 0.0,
            air_friction: 0.0,
            surface_friction: 0.5,
            elasticity: 0.5,
            collides_with_structure: true,
        };
        let mut place = [0.0, 0.0, 0.1];
        let mut velocity = [2.0, 0.0, -6.0];
        assert!(physics.step(&mut place, &mut velocity, 0.01, 0.0, 1.0 / 30.0));
        assert!((velocity[2] - 3.0).abs() < 1e-4, "{velocity:?}");
        assert!((velocity[0] - 1.0).abs() < 1e-4, "{velocity:?}");
        assert!(place[2] >= 0.0);
    }

    /// A plane through the origin facing `normal`, as a level surface.
    #[derive(Debug)]
    struct Plane([f32; 3]);

    impl crate::app::model_preview::particles::ParticleSurface for Plane {
        fn first_hit(&self, from: [f32; 3], step: [f32; 3]) -> Option<crate::app::model_preview::particles::SurfaceHit> {
            let n = self.0;
            let at = (0..3).map(|k| from[k] * n[k]).sum::<f32>();
            let along = (0..3).map(|k| step[k] * n[k]).sum::<f32>();
            if at < 0.0 || along >= 0.0 || at + along > 0.0 {
                return None;
            }
            let t = at / -along;
            Some(crate::app::model_preview::particles::SurfaceHit { point: std::array::from_fn(|k| from[k] + step[k] * t), normal: n, world_up: n[2] })
        }
    }

    fn bouncy() -> PointPhysics {
        PointPhysics { mass_over_radius_cubed: 1.0, air_buoyancy: 0.0, air_friction: 0.0, surface_friction: 0.5, elasticity: 0.5, collides_with_structure: true }
    }

    /// CE-FX-AUDIT: against a level surface (`point_physics_update`
    /// `0x826150`) a floor gives what the preview's flat floor gives (the
    /// same split on the normal); a wall facing −x turns a point going +x
    /// back by the elasticity and keeps the friction's share along it.
    /// Control: without `structure collisions` the point goes through.
    #[test]
    fn a_point_meets_a_level_surface_as_the_game_splits_its_velocity() {
        let floor = Plane([0.0, 0.0, 1.0]);
        let (mut a, mut va) = ([0.0, 0.0, 0.1], [2.0, 0.0, -6.0]);
        let (mut b, mut vb) = (a, va);
        let physics = bouncy();
        assert!(physics.step(&mut a, &mut va, 0.01, 0.0, 1.0 / 30.0));
        assert!(physics.step_over(&mut b, &mut vb, 0.01, Ground { height: 0.0, surface: Some(&floor), water: None }, 1.0 / 30.0));
        for k in 0..3 {
            assert!((va[k] - vb[k]).abs() < 1e-4 && (a[k] - b[k]).abs() < 1e-4, "the floor agrees: {a:?} {va:?} / {b:?} {vb:?}");
        }
        // A wall at x = 0 facing −x, approached from x < 0.
        let wall = Plane([-1.0, 0.0, 0.0]);
        let mut place = [-0.05, 0.0, 0.0];
        let mut velocity = [3.0, 1.0, 0.0];
        assert!(physics.step_over(&mut place, &mut velocity, 0.01, Ground { height: -1.0e9, surface: Some(&wall), water: None }, 1.0 / 30.0));
        assert!((velocity[0] + 1.5).abs() < 1e-4 && (velocity[1] - 0.5).abs() < 1e-4, "bounced back: {velocity:?}");
        assert!(place[0] <= 0.0, "kept on its side: {place:?}");
        // What it touched: a wall's normal is level (no rest there), a
        // floor's faces up.
        let (mut p, mut v) = ([-0.05, 0.0, 0.0], [3.0, 1.0, 0.0]);
        assert_eq!(physics.step_touching(&mut p, &mut v, 0.01, Ground { height: -1.0e9, surface: Some(&wall), water: None }, 1.0 / 30.0), Some(0.0));
        let (mut p, mut v) = ([0.0, 0.0, 0.1], [2.0, 0.0, -6.0]);
        assert_eq!(physics.step_touching(&mut p, &mut v, 0.01, Ground { height: 0.0, surface: Some(&floor), water: None }, 1.0 / 30.0), Some(1.0));
        // Control: no structure collisions, straight through.
        let ghost = PointPhysics { collides_with_structure: false, ..bouncy() };
        let mut place = [-0.05, 0.0, 0.0];
        let mut velocity = [3.0, 1.0, 0.0];
        assert!(!ghost.step_over(&mut place, &mut velocity, 0.01, Ground { height: -1.0e9, surface: Some(&wall), water: None }, 1.0 / 30.0));
        assert!(place[0] > 0.0 && velocity[0] == 3.0, "through the wall: {place:?} {velocity:?}");
    }
}
