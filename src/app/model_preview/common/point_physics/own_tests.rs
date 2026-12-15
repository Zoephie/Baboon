//! Tests of `crate::app::model_preview::common::point_physics` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_tags::TagFile;
#[allow(unused_imports)]
use crate::app::model_preview::common::fields::has_flag;

#[allow(unused_imports)]
use crate::app::model_preview::common::point_physics::*;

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
