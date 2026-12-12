use crate::app::export::load_referenced_tag_from_source;
use super::*;
use crate::app::model_preview::common::random::Random;
use crate::app::model_preview::harness::kit::{kit_root, kit_source};
use crate::core::game::GameId;
use blam_tags::TagFunction;
use std::sync::Arc;

#[test]
fn a_custom_shape_picks_its_point_by_radius_and_strays_by_angle() {
    let mut random = Random(1);
    let point = |x: f32| CustomPoint {
        position: [x, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
    };
    let points = [point(1.0), point(2.0), point(3.0), point(4.0)];
    assert_eq!(
        emit_from_points(&points, 0.0, 0.0, &mut random),
        (point(1.0).position, [0.0, 0.0, 1.0])
    );
    assert_eq!(
        emit_from_points(&points, 0.5, 0.0, &mut random).0,
        point(3.0).position
    );
    assert_eq!(
        emit_from_points(&points, 1.0, 0.0, &mut random).0,
        point(4.0).position,
        "the last, not past it"
    );
    assert_eq!(
        emit_from_points(&points, -1.0, 0.0, &mut random).0,
        point(1.0).position
    );
    let (_, strayed) = emit_from_points(&points, 0.0, 90.0, &mut random);
    assert!(strayed != [0.0, 0.0, 1.0]);
    assert_eq!(
        emit_from_points(&[], 0.5, 0.0, &mut random),
        ([0.0; 3], [0.0; 3])
    );
}

#[test]
fn only_odst_and_reach_let_a_particle_that_faces_nothing_stay_still() {
    let rules = |game| ParticleRules::of(Some(game));
    let (halo3, odst, reach) = (
        &rules(GameId::Halo3),
        &rules(GameId::Halo3Odst),
        &rules(GameId::HaloReach),
    );
    assert!(still_particles_move(halo3, Billboard::ScreenFacing));
    assert!(!still_particles_move(odst, Billboard::ScreenFacing));
    assert!(still_particles_move(odst, Billboard::ScreenParallel));
    assert!(still_particles_move(odst, Billboard::VelocityHorizontal));
    assert!(!still_particles_move(reach, Billboard::ScreenFacing));
    assert!(still_particles_move(reach, Billboard::ScreenPerpendicular));
}

#[test]
fn a_lod_left_empty_takes_the_postprocess_defaults() {
    assert_eq!(
        baked_lod([0.0; 4], true, [].into_iter()),
        [0.0, 20.0, 1.0, 5.0]
    );
    assert_eq!(
        baked_lod([0.0; 4], true, [150.0].into_iter()),
        [-0.1, 20.0, 3.0, 5.0]
    );
    assert_eq!(
        baked_lod([0.0; 4], false, [150.0].into_iter()),
        [0.0, 20.0, 1.0, 5.0],
        "not for one camera"
    );
    assert_eq!(
        baked_lod([1.0, 8.0, 2.0, 3.0], true, [150.0].into_iter()),
        [1.0, 8.0, 2.0, 3.0]
    );
}

#[test]
fn a_direction_turns_around_rather_than_across() {
    let ends = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let middle = slerped(ends, 0.5);
    assert!(
        (dot(middle, middle).sqrt() - 1.0).abs() < 1e-3,
        "{middle:?}"
    );
    assert!((slerped(ends, 0.0)[0] - 1.0).abs() < 1e-3);
    assert!((slerped(ends, 1.0)[1] - 1.0).abs() < 1e-3);
    let same = slerped([[0.0, 0.0, 2.0], [0.0, 0.0, 2.0]], 0.5);
    assert!(same.iter().all(|axis| axis.is_finite()));
}

/// F15-TURF: s3d_turf's steam self-acceleration runs from (0.05, 0.05,
/// 0.05) to its negative. The shader's single-precision `safe_normalize`
/// leaves the cosine at −0.99999994, not −1, so the turn is finite and is
/// the limit `from · cos(t π)` within the cancellation (1e-4): whole at
/// either end, nothing halfway. Control: ends that normalize to exactly
/// opposite ways ((0, 0, 0.1)) give NaN, the shader's 0/0; ends a quarter
/// turn apart still turn along the arc (the middle unit length).
#[test]
fn opposite_ends_turn_through_nothing() {
    let ends = [[0.05, 0.05, 0.05], [-0.05, -0.05, -0.05]];
    for step in 0..=20 {
        let t = step as f32 / 20.0;
        let at = slerped(ends, t);
        assert!(at.iter().all(|axis| axis.is_finite()), "t {t}: {at:?}");
        let expected = 0.05 * (t * std::f32::consts::PI).cos();
        assert!(at.iter().all(|axis| (axis - expected).abs() < 1e-4), "t {t}: {at:?}, the limit {expected}");
    }
    assert!(slerped([[0.0, 0.0, 0.1], [0.0, 0.0, -0.1]], 0.5).iter().any(|axis| !axis.is_finite()), "control: exactly opposite is the shader's NaN");
    assert!(slerped(ends, 0.5).iter().all(|axis| axis.abs() < 1e-6));
    let middle = slerped([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], 0.5);
    assert!((dot(middle, middle).sqrt() - 1.0).abs() < 1e-3, "control: {middle:?}");
}

#[test]
fn only_what_landed_slowly_rests() {
    assert!(comes_to_rest(true, [0.2, 0.0, 0.0]));
    assert!(!comes_to_rest(true, [0.3, 0.0, 0.0]));
    assert!(!comes_to_rest(false, [0.0; 3]));
}

#[test]
fn a_line_runs_along_y_and_a_breakable_has_nothing_of_its_own() {
    let mut random = Random(3);
    let (place, _) = emit(EmissionShape::Line, 2.0, 0.0, false, &mut random);
    assert_eq!(place[0], 0.0);
    assert!(place[1].abs() <= 2.0 && place[1] != 0.0);
    assert_eq!(
        emit(EmissionShape::Breakable, 2.0, 30.0, false, &mut random),
        ([0.0; 3], [0.0; 3])
    );
}

#[test]
fn an_impact_with_no_size_sprays_from_one_point_at_its_angle() {
    let mut random = Random(5);
    for shape in [EmissionShape::ImpactContour, EmissionShape::ImpactArea] {
        let (place, velocity) = emit(shape, 9.0, 60.0, false, &mut random);
        assert_eq!(place, [0.0; 3]);
        assert!((velocity[0] - 0.5).abs() < 1e-5);
        assert!((dot(velocity, velocity) - 1.0).abs() < 1e-5);
    }
}

#[test]
fn a_flat_distortion_keeps_its_lean_and_a_curved_one_tilts_it() {
    let plane = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    assert_eq!(curved_lean(plane, plane, [1.0, 0.0], 0.0)[0], plane[0]);
    let curved = curved_lean(plane, plane, [1.0, 0.0], 0.5);
    assert!(curved[0][2].abs() > 0.5, "{curved:?}");
    assert!(
        (curved[1][1] - 1.0).abs() < 1e-3,
        "the axis itself stays: {curved:?}"
    );
}

#[test]
fn a_particles_axes_look_along_it_and_a_still_one_gets_a_default() {
    let axes = axes_along([0.0, 2.0, 0.0]);
    assert_eq!(axes[0], [0.0, 1.0, 0.0]);
    assert!(dot(axes[1], axes[0]).abs() < 1e-6 && dot(axes[2], axes[0]).abs() < 1e-6);
    assert_eq!(axes_along([0.0; 3])[0], [1.0, 0.0, 0.0]);
}

#[test]
fn an_older_tags_names_read_as_the_same_inputs() {
    assert_eq!(
        ParticleInput::named("emitter age"),
        ParticleInput::SystemAge
    );
    assert_eq!(
        ParticleInput::named("emitter random"),
        ParticleInput::SystemRandom
    );
    assert_eq!(
        ParticleInput::named("emitter correlation 2"),
        ParticleInput::SystemSeed(1)
    );
    assert_eq!(ParticleInput::named("system lod"), ParticleInput::Lod);
    assert_eq!(ParticleInput::named("no such input"), ParticleInput::Other);
}

#[test]
fn a_scale_multiplies_what_a_property_reads() {
    let state = ParticleState::default();
    let rate = ParticleProperty::fixed(2.0).unwrap();
    assert_eq!(rate.scalar(&state), 2.0);
    assert_eq!(rate.scaled(30.0).scalar(&state), 60.0);
}

#[test]
fn a_lightmap_tint_is_the_probes_constant_and_keeps_only_two_stops() {
    let scale = (4.0 * std::f32::consts::PI).sqrt();
    let mut lighting = [[0.0; 4]; 10];
    lighting[0] = [0.5 * scale, 0.25 * scale, 0.0, 0.0];
    let tint = lightmap_tint(&lighting);
    assert!((tint[0] - 0.5).abs() < 1e-5 && (tint[1] - 0.25).abs() < 1e-5);
    lighting[0] = [16.0 * scale, 8.0 * scale, 0.0, 0.0];
    let tint = lightmap_tint(&lighting);
    assert!((tint[0] - 2.0).abs() < 1e-5, "{tint:?}");
}

#[test]
fn detail_fades_in_and_out_across_its_feathers() {
    let lod = Some([10.0, 100.0, 10.0, 20.0]);
    assert_eq!(lod_amount(None, 1000.0), 1.0, "always");
    assert_eq!(lod_amount(lod, 5.0), 0.0);
    assert_eq!(lod_amount(lod, 15.0), 0.5);
    assert_eq!(lod_amount(lod, 50.0), 1.0);
    assert_eq!(lod_amount(lod, 90.0), 0.5);
    assert_eq!(lod_amount(lod, 150.0), 0.0);
}

#[test]
fn a_particle_falling_through_the_ground_bounces_off_it() {
    let ground = ([0.0, 0.0, 1.0], 0.0);
    let (place, velocity) =
        bounce([0.0, 0.0, 0.1], [1.0, 0.0, -2.0], ground, 0.1, 0.5, 0.25).unwrap();
    assert!((place[2] - PUSH_OUT).abs() < 1e-6, "{place:?}");
    assert!(
        (place[0] - 0.05).abs() < 1e-6,
        "stopped where it met: {place:?}"
    );
    assert_eq!(velocity, [0.75, 0.0, 1.0]);
}

#[test]
fn a_step_that_stays_above_or_below_the_ground_meets_nothing() {
    let ground = ([0.0, 0.0, 1.0], 0.0);
    assert_eq!(
        bounce([0.0, 0.0, 1.0], [0.0, 0.0, -1.0], ground, 0.1, 0.5, 0.5),
        None
    );
    assert_eq!(
        bounce([0.0, 0.0, -1.0], [0.0, 0.0, -1.0], ground, 0.1, 0.5, 0.5),
        None
    );
    assert_eq!(
        bounce([0.0, 0.0, 0.1], [0.0, 0.0, 5.0], ground, 0.1, 0.5, 0.5),
        None
    );
}

#[test]
fn the_ground_is_found_from_a_lifted_frame_too() {
    // A frame 2 above the ground: its origin is 2 up from the plane.
    let hit = bounce(
        [0.0, 0.0, -1.9],
        [0.0, 0.0, -2.0],
        ([0.0, 0.0, 1.0], 2.0),
        0.1,
        0.0,
        0.0,
    );
    assert!(hit.is_some());
}

#[test]
fn a_turn_about_x_carries_y_to_z_and_leaves_x() {
    let turned = axis_rotation([1.0, 0.0, 0.0], std::f32::consts::FRAC_PI_2);
    assert!((turned[0][0] - 1.0).abs() < 1e-6);
    assert!((turned[1][2] - 1.0).abs() < 1e-6, "{turned:?}");
    assert!((turned[2][1] + 1.0).abs() < 1e-6, "{turned:?}");
}

#[test]
fn a_reference_axis_rotates_the_picked_axis_round() {
    let mut random = Random(1);
    assert_eq!(
        ParticleAxis::Constant.pick(0, 0.0, &mut random),
        [1.0, 0.0, 0.0]
    );
    assert_eq!(
        ParticleAxis::Constant.pick(1, 0.0, &mut random),
        [0.0, 1.0, 0.0]
    );
    assert_eq!(
        ParticleAxis::Constant.pick(2, 0.0, &mut random),
        [0.0, 0.0, 1.0]
    );
}

#[test]
fn a_whole_sprite_sits_around_its_place_and_an_offset_pins_its_edge() {
    let whole = [0.0, 1.0, 0.0, 1.0];
    assert_eq!(
        sprite_corner(whole, [0.5, 0.5], [0.0, 0.0], 1.0),
        [-1.0, -1.0, 2.0, 2.0]
    );
    // `blast_wave_half`: the left edge at the origin.
    assert_eq!(
        sprite_corner(whole, [0.5, 0.5], [-0.5, 0.0], 1.0),
        [0.0, -1.0, 2.0, 2.0]
    );
    // The sign of y is the other way.
    assert_eq!(
        sprite_corner(whole, [0.5, 0.5], [0.0, -0.5], 1.0),
        [-1.0, -2.0, 2.0, 2.0]
    );
}

#[test]
fn a_narrow_sprite_narrows_and_a_wide_plate_widens() {
    let narrow = sprite_corner([0.0, 0.5, 0.0, 1.0], [0.25, 0.5], [0.0, 0.0], 1.0);
    assert_eq!(narrow, [-0.5, -1.0, 1.0, 2.0]);
    let wide = sprite_corner([0.0, 1.0, 0.0, 1.0], [0.5, 0.5], [0.0, 0.0], 2.0);
    assert_eq!(wide, [-2.0, -1.0, 4.0, 2.0]);
}

/// Inputs read by either spelling, as `read_enum_option` gives them.
#[test]
fn inputs_read_by_either_of_their_names() {
    assert_eq!(ParticleInput::named("system age"), ParticleInput::SystemAge);
    assert_eq!(ParticleInput::named("emitter age"), ParticleInput::SystemAge);
    assert_eq!(
        ParticleInput::named("particle correlation 3"),
        ParticleInput::Seed(2)
    );
    assert_eq!(ParticleInput::named("no such state"), ParticleInput::Other);
}

#[test]
fn randoms_take_seeds_in_turn_and_wrap() {
    let mut seeds = SeedAllocator::default();
    let mut take = |mut input| {
        seeds.allocate(&mut input);
        input
    };
    // Past the last seed of each kind the count comes round to the first.
    for turn in 0..=SEEDS {
        assert_eq!(take(ParticleInput::Random), ParticleInput::Seed(turn % SEEDS));
    }
    for turn in 0..=SYSTEM_SEEDS {
        assert_eq!(
            take(ParticleInput::SystemRandom),
            ParticleInput::SystemSeed(turn % SYSTEM_SEEDS)
        );
    }
    assert_eq!(take(ParticleInput::Random), ParticleInput::Seed(1));
    assert_eq!(take(ParticleInput::Age), ParticleInput::Age);
}

#[test]
fn a_sprayer_starts_at_the_origin_inside_its_cone() {
    let mut random = Random(7);
    for _ in 0..50 {
        let (place, direction) = emit(EmissionShape::Sprayer, 2.0, 10.0, false, &mut random);
        assert_eq!(place, [0.0; 3]);
        assert!(
            direction[0] >= 10f32.to_radians().cos() - 1e-5,
            "{direction:?}"
        );
    }
}

#[test]
fn a_globe_starts_on_its_radius_heading_out_and_an_implode_in() {
    let mut random = Random(9);
    let (place, direction) = emit(EmissionShape::Globe, 2.0, 0.0, false, &mut random);
    assert!((dot(place, place).sqrt() - 2.0).abs() < 1e-4);
    assert!(dot(place, direction) > 0.0);
    let (place, direction) = emit(EmissionShape::Implode, 2.0, 0.0, false, &mut random);
    assert!(dot(place, direction) < 0.0);
}

#[test]
fn a_one_shot_stops_short_of_wrapping_and_a_single_frame_never_moves() {
    assert_eq!(frame_variant(0.5, 4, false, false), 2.0);
    assert_eq!(frame_variant(0.5, 4, true, false), 1.5);
    assert_eq!(frame_variant(0.25, 4, false, true), 3.0);
    assert_eq!(frame_variant(0.9, 1, false, false), 0.0);
}

#[test]
fn the_same_seed_runs_the_same() {
    let (mut a, mut b) = (Random(3), Random(3));
    let (mut c, mut d) = (Random(3), Random(4));
    for _ in 0..4 {
        assert_eq!(a.next(), b.next());
        // Draw for draw, a neighbouring seed runs differently.
        assert_ne!(c.next(), d.next());
    }
}

/// `decide_whether_cpu_or_gpu`: forcing the processor wins, then forcing
/// the card; otherwise the card takes a particle with no attachments
/// whose movement asks for nothing past `physics`, and a particle with no
/// attachments moves to the card when it rests unless something was forced.
#[test]
fn tool_puts_an_emitter_on_the_card_only_when_nothing_needs_the_processor() {
    use ParticleUpdate::{Cpu, Gpu};
    // The set options, as has_flag names them.
    let named = |names: &'static [&'static str]| move |wanted: &str| names.contains(&wanted);
    let decide =
        |system: &'static [&'static str], attachments, movement: &'static [&'static str]| {
            particle_update(named(system), attachments, named(movement))
        };
    assert_eq!(decide(&[], false, &[]), (Gpu, true));
    assert_eq!(decide(&[], false, &["physics"]), (Gpu, true));
    assert_eq!(
        decide(&[], true, &["physics"]),
        (Cpu, false),
        "attachments play on the processor"
    );
    assert_eq!(
        decide(&[], false, &["physics", "collide with structure"]),
        (Cpu, true),
        "on to the card at rest"
    );
    assert_eq!(decide(&[], false, &["swarm"]), (Cpu, true));
    assert_eq!(
        decide(&["force gpu updating"], true, &["wind"]),
        (Gpu, false)
    );
    let force_cpu = &["force cpu updating"];
    assert_eq!(
        decide(force_cpu, false, &["collide with structure"]),
        (Cpu, false),
        "forced stays put"
    );
    let both = &["force cpu updating", "force gpu updating"];
    assert_eq!(
        decide(both, false, &[]),
        (Cpu, false),
        "forcing the processor wins"
    );
}

/// Tool keeps one movement for each flagged kind, in its table's order
/// whatever order the tag lists them in.
#[test]
fn movements_follow_the_flags_in_tools_order() {
    use ParticleController::{Collider, Flock, Physics};
    // The set options, as has_flag names them.
    let named = |names: &'static [&'static str]| move |wanted: &str| names.contains(&wanted);
    assert_eq!(
        flagged_controllers(named(&["collide with bipeds", "swarm", "physics"])),
        [Physics, Flock, Collider]
    );
    assert_eq!(flagged_controllers(named(&[])), []);
}

/// The first emitter of an effect's first system, from the Halo 3 kit.
fn kit_emitter(root: &std::path::Path, path: &str) -> Arc<Emitter> {
    let source = crate::app::model_preview::harness::kit::kit_source_at(root, GameId::Halo3);
    let effect = load_referenced_tag_from_source(&source, path, "effect", *b"effe").unwrap();
    let event = elements(effect.root(), "events")
        .into_iter()
        .next()
        .unwrap();
    let system = elements(event, "particle systems")
        .into_iter()
        .next()
        .unwrap();
    Arc::clone(
        &read_system_parts(
            &crate::app::model_preview::load::TagReader::new(&source),
            system,
        )
        .unwrap()
        .emitters[0],
    )
}

/// With `BLAM_TEST_H3EK`: plain physics goes on the card, colliding stays
/// on the processor, and a template's movements need the emitter's own
/// flags, as tool's `postprocess_internal` keeps them.
#[test]
fn kit_emitters_update_where_tool_puts_them_and_move_as_their_flags_say() {
    let Some(root) = kit_root(GameId::Halo3) else {
        return;
    };
    let plain = kit_emitter(
        &root,
        "fx\\cinematics\\120lc_activation\\02\\shot_03\\halochunk_impact",
    );
    assert_eq!(plain.update, ParticleUpdate::Gpu);
    assert_eq!(plain.controllers, [ParticleController::Physics]);
    let state = ParticleState {
        system_age: 0.5,
        effect_a: 1.0,
        effect_b: 1.0,
        lod: 1.0,
        ..Default::default()
    };
    let physics = plain
        .physics
        .as_ref()
        .map(|physics| physics.on_card(&state));
    assert_eq!(
        physics,
        Some([0.0, 2.0, 1.0]),
        "gravity, air and rotational friction"
    );
    let colliding = kit_emitter(
        &root,
        "fx\\cinematics\\100ld_confront_truth\\07\\shot_04\\tentacle_erupt",
    );
    assert_eq!(colliding.update, ParticleUpdate::Cpu);
    assert!(
        colliding
            .controllers
            .contains(&ParticleController::Collider)
    );
    // `_default`'s physics, with none of the emitter's own flags set.
    let unflagged = kit_emitter(
        &root,
        "fx\\cinematics\\040lb_cov_flee\\08\\shot_4\\flood_spew",
    );
    assert!(
        unflagged.controllers.is_empty(),
        "{:?}",
        unflagged.controllers
    );
    assert!(
        unflagged.physics.is_none(),
        "the template's physics is not the emitter's"
    );
}

/// On the card a particle's spawn frame moves nothing; after that it moves
/// by the velocity it had before its emitter's air friction (2 here, with
/// no gravity) slows it, where the processor slows it first.
#[test]
fn a_particle_on_the_card_waits_a_frame_then_moves_before_it_accelerates() {
    let Some(root) = kit_root(GameId::Halo3) else {
        return;
    };
    let emitter = kit_emitter(
        &root,
        "fx\\cinematics\\120lc_activation\\02\\shot_03\\halochunk_impact",
    );
    let particle = Particle {
        spawned_this_frame: true,
        velocity: [1.0, 0.0, 0.0],
        ..test_particle()
    };
    let (mut particles, mut ended, dt) = (vec![particle], Vec::new(), 1.0 / 60.0);
    let state = ParticleState {
        system_age: 0.5,
        effect_a: 1.0,
        effect_b: 1.0,
        lod: 1.0,
        ..Default::default()
    };
    emitter.step(state, &mut particles, dt, [0.0; 3], ParticleDeaths { ended: &mut ended, dies_at_rest: false }, None);
    assert_eq!(
        (particles[0].position, particles[0].age),
        ([0.0; 3], 0.0),
        "the spawn frame"
    );
    emitter.step(state, &mut particles, dt, [0.0; 3], ParticleDeaths { ended: &mut ended, dies_at_rest: false }, None);
    assert_eq!(
        particles[0].position[0], dt,
        "it moved by the velocity it had"
    );
    assert_eq!(
        particles[0].velocity[0],
        1.0 - 2.0 * dt,
        "then friction took some off"
    );
}

/// With `BLAM_TEST_H3EK`: a colliding emitter's particle that stops on the
/// ground moves to the card, with a thousandth of a unit a second left and
/// no physics; its first frame there moves nothing.
#[test]
fn a_particle_at_rest_moves_to_the_card_and_drifts() {
    let Some(root) = kit_root(GameId::Halo3) else {
        return;
    };
    let emitter = kit_emitter(
        &root,
        "fx\\cinematics\\100ld_confront_truth\\07\\shot_04\\tentacle_erupt",
    );
    assert_eq!(
        (emitter.update, emitter.card_at_rest),
        (ParticleUpdate::Cpu, true)
    );
    let particle = Particle {
        landed: true,
        velocity: [0.1, 0.0, 0.0],
        rotation_rate: 0.5,
        ..test_particle()
    };
    let (mut particles, mut ended, dt) = (vec![particle], Vec::new(), 1.0 / 60.0);
    let state = ParticleState {
        system_age: 0.5,
        effect_a: 1.0,
        effect_b: 1.0,
        lod: 1.0,
        ..Default::default()
    };
    emitter.step(state, &mut particles, dt, [0.0; 3], ParticleDeaths { ended: &mut ended, dies_at_rest: true }, None);
    let rested = particles[0].clone();
    assert!(rested.on_card && rested.rotation_rate == 0.0, "{rested:?}");
    assert!((dot(rested.velocity, rested.velocity).sqrt() - 0.001).abs() < 1e-6);
    emitter.step(state, &mut particles, dt, [0.0; 3], ParticleDeaths { ended: &mut ended, dies_at_rest: true }, None);
    assert_eq!(particles.len(), 1, "on the card it no longer dies at rest");
    assert_eq!(
        particles[0].position, rested.position,
        "its first frame there"
    );
    emitter.step(state, &mut particles, dt, [0.0; 3], ParticleDeaths { ended: &mut ended, dies_at_rest: true }, None);
    let moved: [f32; 3] =
        std::array::from_fn(|axis| rested.position[axis] + rested.velocity[axis] * dt);
    assert_eq!(particles[0].position, moved, "it drifts by what it kept");
}

/// Halo 3 and ODST's state list writes `particle rotation` as 0 and
/// never writes `distance from emitter`; Halo 2 reads the particle's own
/// rotation.
#[test]
fn only_halo_2_reads_a_particles_rotation() {
    let resolved = |mut seeds: SeedAllocator, name: &str| {
        let mut input = ParticleInput::named(name);
        seeds.allocate(&mut input);
        input.of(&ParticleState {
            rotation: 0.25,
            ..Default::default()
        })
    };
    assert_eq!(
        resolved(SeedAllocator::default(), "particle rotation"),
        0.25,
        "Halo 2"
    );
    assert_eq!(
        resolved(
            SeedAllocator::counting(),
            "particle rotation{physics rotation}"
        ),
        0.0
    );
    assert_eq!(
        resolved(SeedAllocator::counting(), "distance from emitter"),
        0.0
    );
}

/// A property whose function is not constant, reading `input` (and
/// `range`, ranged or not).
fn varying(input: ParticleInput, range: ParticleInput, ranged: bool) -> ParticleProperty {
    use blam_tags::tag_function::{FunctionEncoding, FunctionType, H2Function};
    let mut function = H2Function::new(FunctionType::Identity);
    function.set_clamp_range(0.0, 1.0).unwrap();
    function.set_ranged(ranged);
    let function = TagFunction::parse_encoded(FunctionEncoding::H2, &function.to_bytes()).unwrap();
    assert!(function.as_constant().is_none() && function.is_ranged() == ranged);
    ParticleProperty {
        input,
        range,
        function: Arc::new(function),
        ..ParticleProperty::fixed(0.0).unwrap()
    }
}

fn seeded(seeds: &mut SeedAllocator, mut input: ParticleInput) -> ParticleInput {
    seeds.allocate(&mut input);
    input
}

/// `particle_state_list.hlsl`'s state 20 is a tenth of the speed, read
/// by name only in Reach's schema; 17 to 19 have no writer.
#[test]
fn reach_reads_a_tenth_of_the_speed_as_particle_velocity() {
    assert_eq!(
        ParticleInput::named("particle velocity"),
        ParticleInput::Velocity
    );
    for unwritten in [
        "distance from emitter",
        "particle simulation a",
        "particle simulation b",
    ] {
        assert_eq!(
            ParticleInput::named(unwritten),
            ParticleInput::Other,
            "{unwritten}"
        );
    }
    let particle = Particle {
        velocity: [3.0, 0.0, 4.0],
        ..test_particle()
    };
    let state = particle.state(ParticleState::default());
    assert_eq!(ParticleInput::Velocity.of(&state), 0.5);
    assert_eq!(
        ParticleInput::Velocity.of(&ParticleState::default()),
        0.0,
        "nothing at a spawn"
    );
}

/// `g_render_time+0x18`: seconds summed, not Halo 3's fraction of one,
/// coming round at MCC's signed limit.
#[test]
fn reach_game_time_runs_in_seconds_and_comes_round_at_two_hours() {
    assert_eq!(particle_game_time(false, 2.5), 0.5);
    assert_eq!(particle_game_time(true, 2.5), 2.5);
    assert_eq!(particle_game_time(true, 7199.0), 7199.0);
    assert_eq!(particle_game_time(true, 7201.0), -7199.0);
}

/// Tool's `allocate_random_seed`: seed 8 first and down, and when all
/// eight are taken, the reuse table from its fifth entry on.
#[test]
fn reach_hands_out_the_highest_free_seed_then_reuses_from_the_fifth() {
    use ParticleInput::{Random, Seed};
    let mut seeds = SeedAllocator::by_taken(0);
    let taken: Vec<_> = (0..10).map(|_| seeded(&mut seeds, Random)).collect();
    let expected = [
        Seed(7),
        Seed(6),
        Seed(5),
        Seed(4),
        Seed(3),
        Seed(2),
        Seed(1),
        Seed(0),
        Seed(6),
        Seed(1),
    ];
    assert_eq!(
        taken, expected,
        "states 25 to 22, 7 to 4, then the table's 24 and 5"
    );
    let mut halo3 = SeedAllocator::counting();
    assert_eq!(seeded(&mut halo3, Random), Seed(0), "Halo 3 counts up");
}

/// What a property reads by name is taken already, so a random goes
/// around it rather than reading the same stream.
#[test]
fn reach_steps_around_a_seed_read_by_name() {
    use ParticleInput::{Random, Seed, SystemRandom, SystemSeed};
    let explicit = ParticleInput::named("particle correlation 4").state_bit();
    let mut seeds = SeedAllocator::by_taken(explicit);
    let taken: Vec<_> = (0..8).map(|_| seeded(&mut seeds, Random)).collect();
    assert_eq!(
        taken[3..],
        [Seed(4), Seed(2), Seed(1), Seed(0), Seed(6)],
        "seed 4 skipped"
    );
    let mut seeds = SeedAllocator::by_taken(0);
    let systems: Vec<_> = (0..5).map(|_| seeded(&mut seeds, SystemRandom)).collect();
    let expected = [
        SystemSeed(3),
        SystemSeed(2),
        SystemSeed(1),
        SystemSeed(0),
        SystemSeed(3),
    ];
    assert_eq!(
        systems, expected,
        "27, 26, 9, 8, then the four-long table's fifth, 27"
    );
    assert_eq!(
        seeded(&mut seeds, ParticleInput::Rotation),
        ParticleInput::Other,
        "Reach writes 0 there"
    );
}

/// Reach's `used_states` and allocation read a range only when the
/// function is ranged; Halo 3's allocate it whatever.
#[test]
fn reach_seeds_a_range_only_when_the_function_is_ranged() {
    use ParticleInput::{Random, Seed};
    let flat = varying(Random, Random, false);
    assert_eq!(flat.used_states(), Random.state_bit());
    let mut reach = flat.clone();
    reach.allocate(&mut SeedAllocator::by_taken(0));
    assert_eq!((reach.input, reach.range), (Seed(7), Random));
    let mut halo3 = flat;
    halo3.allocate(&mut SeedAllocator::counting());
    assert_eq!((halo3.input, halo3.range), (Seed(0), Seed(1)));
    let mut ranged = varying(Random, Random, true);
    ranged.allocate(&mut SeedAllocator::by_taken(0));
    assert_eq!((ranged.input, ranged.range), (Seed(7), Seed(6)));
}

/// A Reach controller marks each parameter's own states just before its
/// randoms take seeds: here the third parameter reads system seed 2 by
/// name, so its random modifier cannot take it too.
#[test]
fn a_reach_controller_marks_each_parameter_before_seeding_it() {
    use ParticleInput::{SystemRandom, SystemSeed};
    let named = ParticleInput::named("system correlation 2");
    let parameters = [
        varying(SystemRandom, SystemRandom, false),
        varying(SystemRandom, SystemRandom, false),
        ParticleProperty {
            adds: Some(true),
            modifier: SystemRandom,
            ..varying(named, SystemRandom, false)
        },
    ];
    let run = |mut seeds: SeedAllocator| {
        let mut parameters = parameters.clone();
        parameters
            .iter_mut()
            .for_each(|parameter| parameter.allocate(&mut seeds));
        (parameters[2].modifier, seeds.used())
    };
    let (modifier, used) = run(SeedAllocator::by_taken_controller());
    assert_eq!(
        modifier,
        SystemSeed(0),
        "state 8, since 9 is the parameter's own"
    );
    let seeds = [27, 26, 9, 8]
        .iter()
        .fold(0, |used, state| used | 1 << state);
    assert_eq!(
        used & ALLOCATED_STATES,
        seeds,
        "and `system random` itself, which the emitter drops"
    );
    assert_eq!(
        run(SeedAllocator::by_taken(0)).0,
        SystemSeed(1),
        "unmarked, it takes 9"
    );
}

/// Reach seeds an emitter's properties in tag order, the axis angle
/// fifth; Halo 3 and ODST seed the axis angle last.
#[test]
fn reach_seeds_the_emission_axis_angle_fifth_and_halo_3_last() {
    let seeded = |reach: bool| {
        let random = || varying(ParticleInput::Random, ParticleInput::Other, false);
        let mut properties: [_; 18] = std::array::from_fn(|_| random());
        let mut seeds = if reach {
            SeedAllocator::by_taken(0)
        } else {
            SeedAllocator::counting()
        };
        for at in emitter_seed_order(reach) {
            properties[at].allocate(&mut seeds);
        }
        properties.map(|property| property.input)
    };
    assert_eq!(EMITTER_PROPERTIES[4], "emission axis angle");
    assert_eq!(
        seeded(true)[4],
        ParticleInput::Seed(3),
        "the fifth: state 7"
    );
    assert_eq!(
        seeded(false)[4],
        ParticleInput::Seed(17 % SEEDS),
        "the eighteenth, counted"
    );
    assert_eq!(seeded(false)[5], ParticleInput::Seed(4));
    assert_eq!(emitter_seed_order(false)[17], 4);
}

/// Reach's postprocess derives no near pair and keeps a feather of
/// nothing, so it does not fade in at all.
#[test]
fn a_reach_lod_keeps_its_feathers_and_takes_no_near_pair() {
    assert_eq!(later_baked_lod([0.0; 4]), [0.0, 20.0, 0.0, 5.0]);
    assert_eq!(later_baked_lod([1.0, 8.0, 2.0, 3.0]), [1.0, 8.0, 2.0, 3.0]);
    let reach = Some(later_baked_lod([0.0; 4]));
    assert_eq!(lod_amount(reach, 0.5), 1.0, "no fade in");
    let halo3 = Some(baked_lod([0.0; 4], true, [150.0].into_iter()));
    assert!(
        lod_amount(halo3, 0.5) < 1.0,
        "Halo 3's busy any-camera system fades in"
    );
}

#[test]
fn a_reach_near_fade_of_nothing_fades_over_a_hair() {
    assert_eq!(near_fade_range(true, 0.0), 1.0 / POSTPROCESS_EPSILON);
    assert_eq!(near_fade_range(true, 2.0), 0.5);
    assert!(
        near_fade_range(false, 0.0).is_infinite(),
        "Halo 3's as it was"
    );
}

/// Reach's four new shapes, and the two it emits nothing from here.
#[test]
fn reachs_volumes_fill_their_boxes_and_a_plane_heads_along_x() {
    assert_eq!(EmissionShape::named("cube"), Some(EmissionShape::Cube));
    assert_eq!(
        EmissionShape::named("unweighted line"),
        Some(EmissionShape::UnweightedLine)
    );
    assert_eq!(EmissionShape::named("boat hull surface"), None);
    assert_eq!(EmissionShape::named("jetwash"), None);
    let mut random = Random(11);
    for _ in 0..50 {
        let (place, heading) = emit(EmissionShape::Cube, 2.0, 0.0, false, &mut random);
        assert!(
            place.iter().all(|axis| axis.abs() <= 2.0) && heading == place,
            "out from the centre"
        );
        let (place, heading) = emit(EmissionShape::Cylinder, 3.0, 0.0, false, &mut random);
        assert!(
            place[0].abs() <= 1.0,
            "two units long whatever the radius: {place:?}"
        );
        assert!((place[1] * place[1] + place[2] * place[2]).sqrt() <= 3.0 && heading == place);
        let (place, heading) = emit(EmissionShape::Plane, 2.0, 0.0, false, &mut random);
        assert!(place.iter().all(|axis| axis.abs() <= 2.0) && heading == [1.0, 0.0, 0.0]);
        let (place, _) = emit(EmissionShape::UnweightedLine, 2.0, 0.0, false, &mut random);
        assert!(place[0] == 0.0 && place[2] == 0.0 && place[1].abs() <= 2.0);
    }
    let (place, heading) = emit(EmissionShape::Cube, 2.0, 0.0, true, &mut random);
    assert_ne!(heading, place, "volume velocities are random");
}

/// A system's function values are read once per system per frame. `advance` asked the frame
/// again inside its step loop, and a field that has just reset replays its `PRE_ROLL` -- 6.0 s
/// at 1/60 = 360 steps -- so the first frame of a preview asked the same question 360 times per
/// system, each answer a scan of the objects attached to the frame (the audit's WP19b-01:
/// WP13a-03 removed the copy of the map, this removes the repeated read).
#[test]
fn a_system_step_reads_the_frames_values_once_per_system() {
    use crate::app::model_preview::common::clock::frame_steps;
    use super::rules::PRE_ROLL;
    use std::cell::Cell;

    // `test_emitter` holds every property at 0, which is no spawn rate at all; this one emits.
    let emitter = || {
        Arc::new(Emitter {
            rate: ParticleProperty::fixed(60.0).unwrap(),
            ..test_emitter(EmissionShape::Sprayer)
        })
    };
    let systems: Vec<Arc<ParticleSystem>> = vec![
        Arc::new(ParticleSystem::for_test(0, "speed", vec![emitter()])),
        Arc::new(ParticleSystem::for_test(1, "", vec![emitter()])),
    ];
    let mut values = FunctionValues::new();
    values.insert("speed".to_owned(), 2.0);

    let asks = Cell::new(0usize);
    let mut onsets = EffectOnsets::default();
    let mut field = ParticleField::default();
    field.advance(
        &systems,
        |_object| {
            asks.set(asks.get() + 1);
            Some(&values)
        },
        &mut onsets,
        SimFrame { bones: None, eye: [0.0; 3], time: 0.5, load: 0 },
        -1.0,
    );
    let steps = frame_steps(0.5 - PRE_ROLL, 0.5).count();
    assert!(
        steps > 300,
        "a reset is meant to replay its pre-roll; this one stepped {steps}, so the count below \
         would prove nothing whatever"
    );
    assert_eq!(
        asks.get(),
        systems.len(),
        "one frame of {} systems asked the frame for its values {} times across {steps} steps",
        systems.len(),
        asks.get()
    );

    // A read, not a skip: what the frame's values say decides whether the system that names a
    // function spawns at all -- `system_state` reads 0.0 for a name the frame cannot answer and
    // calls it off -- while the system that names nothing runs either way.
    let made = |field: &ParticleField, system: usize| -> usize {
        field.running[system].iter().map(|run| run.particles.len()).sum()
    };
    assert!(made(&field, 0) > 0, "the scaled system made nothing");
    let mut blank = ParticleField::default();
    let mut onsets = EffectOnsets::default();
    blank.advance(&systems, |_| None, &mut onsets, SimFrame { bones: None, eye: [0.0; 3], time: 0.5, load: 0 }, -1.0);
    assert_eq!(
        made(&blank, 0),
        0,
        "a system whose function the frame does not have spawned anyway, so nothing was reading it"
    );
    assert!(made(&blank, 1) > 0, "and the system that names no function stopped running");

    // A steady frame, one step, reads the same once a system -- and the second frame of the
    // same field does too.
    let asks = Cell::new(0usize);
    field.advance(
        &systems,
        |_object| {
            asks.set(asks.get() + 1);
            Some(&values)
        },
        &mut onsets,
        SimFrame { bones: None, eye: [0.0; 3], time: 0.5 + 1.0 / 60.0, load: 0 },
        -1.0 + 1.0 / 60.0,
    );
    assert_eq!(
        asks.get(),
        systems.len(),
        "a later frame asked {} times for {} systems",
        asks.get(),
        systems.len()
    );
}

/// An emitter with nothing but `shape`, for what reads its fields alone.
fn test_emitter(shape: EmissionShape) -> Emitter {
    let fixed = || ParticleProperty::fixed(0.0).unwrap();
    Emitter {
        update_terms: None,
        update: ParticleUpdate::Gpu,
        card_lerps: false,
        card_at_rest: false,
        spawn_slack: 0.0,
        controllers: Vec::new(),
        shape,
        points: Vec::new(),
        scroll: [0.0; 2],
        axis: ParticleAxis::Constant,
        reference_axis: 0,
        axis_angle: fixed(),
        offset: fixed(),
        direction: fixed(),
        radius: fixed(),
        angle: fixed(),
        starting: fixed(),
        most: fixed(),
        rate: fixed(),
        lifespan: fixed(),
        acceleration: ParticleProperty::fixed_vector([0.0; 3]).unwrap(),
        speed: fixed(),
        rotation: fixed(),
        rotation_rate: fixed(),
        size: fixed(),
        scale: fixed(),
        tint: fixed(),
        alpha: fixed(),
        black_point: fixed(),
        physics: None,
        flock: None,
        collider: None,
        one_at_a_time: false,
        persistent: false,
        bunched: false,
        rotation_given: false,
        volume_random: false,
        axis_scale: [1.0; 3],
        turbulence: None,
    }
}

fn test_particle() -> Particle {
    Particle {
        id: 1,
        colliding: false,
        landed: false,
        resting: false,
        spawned_this_frame: false,
        on_card: false,
        axis: [0.0, 0.0, 1.0],
        age: 0.0,
        inverse_lifespan: 0.1,
        position: [0.0; 3],
        velocity: [0.0; 3],
        rotation: 0.0,
        rotation_rate: 0.0,
        frame: 0.0,
        frame_rate: 0.0,
        seeds: [0.0; SEEDS],
        emission_time: 0.0,
        flip: [false; 3],
        sheltered: false,
        sequence: 0,
        system_seeds: [0.0; SYSTEM_SEEDS],
    }
}

/// `axis scale` scales the place after the shape, and all nothing is ones.
#[test]
fn reachs_axis_scale_flattens_what_its_shape_emits() {
    assert_eq!(later_axis_scale([0.0; 3]), [1.0; 3]);
    assert_eq!(later_axis_scale([0.0, 2.0, 2.0]), [0.0, 2.0, 2.0]);
    let emitter = Emitter {
        axis_scale: [2.0, 1.0, 0.0],
        ..test_emitter(EmissionShape::Plane)
    };
    let (place, _) = emitter.emitted(1.0, 0.0, &mut Random(5));
    let (unscaled, _) = emit(EmissionShape::Plane, 1.0, 0.0, false, &mut Random(5));
    assert_eq!(place, [unscaled[0] * 2.0, unscaled[1], 0.0]);
}

/// A 2 by 1 texture: red on the left, green on the right, half blue.
fn turbulence_image() -> TextureImage {
    TextureImage {
        rgba: vec![255, 0, 128, 255, 0, 255, 128, 255].into(),
        width: 2,
        height: 1,
        repeat_x: true,
        repeat_y: true,
        scale: [1.0; 2],
    }
}

/// The texel at `(birth, seed 5) · scale + offset`, wrapped and blended,
/// less a half and times the strength over the frame.
#[test]
fn turbulence_pushes_by_a_wrapped_blended_texel_less_a_half() {
    let image = turbulence_image();
    let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-3);
    assert!(close(
        sample_wrapped(&image, [0.25, 0.5]),
        [1.0, 0.0, 0.502]
    ));
    assert!(
        close(sample_wrapped(&image, [1.25, 0.5]), [1.0, 0.0, 0.502]),
        "wrapped"
    );
    assert!(
        close(sample_wrapped(&image, [0.5, 0.5]), [0.5, 0.5, 0.502]),
        "blended"
    );
    assert!(
        close(sample_wrapped(&image, [0.0, 0.5]), [0.5, 0.5, 0.502]),
        "blended across the wrap"
    );
    // u = birth · 1 + 0.25, the left texel.
    let push = turbulence_push(&image, [1.0, 0.3, 0.25, 0.0], [0.0, 0.7], 2.0);
    assert!(close(push, [1.0, -1.0, 0.004]), "{push:?}");
}

/// On the card, turbulence moves a particle after its velocity does and
/// before it accelerates, and not on its spawn frame.
#[test]
fn a_turbulent_particle_on_the_card_is_pushed_after_it_moves() {
    let turbulence = ParticleTurbulence {
        strength: ParticleProperty::fixed(2.0).unwrap(),
        xform: [1.0, 0.3, 0.25, 0.0].map(|value| ParticleProperty::fixed(value).unwrap()),
        image: turbulence_image(),
    };
    let emitter = Emitter {
        turbulence: Some(turbulence),
        ..test_emitter(EmissionShape::Sprayer)
    };
    let particle = Particle {
        spawned_this_frame: true,
        velocity: [1.0, 0.0, 0.0],
        ..test_particle()
    };
    let (mut particles, mut ended, dt) = (vec![particle], Vec::new(), 0.5);
    emitter.step(
        ParticleState::default(),
        &mut particles,
        dt,
        [0.0; 3],
        ParticleDeaths {
            ended: &mut ended,
            dies_at_rest: false,
        },
        None,
    );
    assert_eq!(particles[0].position, [0.0; 3], "the spawn frame");
    emitter.step(
        ParticleState::default(),
        &mut particles,
        dt,
        [0.0; 3],
        ParticleDeaths {
            ended: &mut ended,
            dies_at_rest: false,
        },
        None,
    );
    let [x, y, z] = particles[0].position;
    // Moved a half along x, then pushed by the left texel less a half,
    // (0.5, -0.5, 0.002), at a strength of 2 over half a second.
    let near =
        (x - (0.5 + 0.5)).abs() < 1e-4 && (y + 0.5).abs() < 1e-4 && (z - 0.00196).abs() < 1e-4;
    assert!(near, "{:?}", particles[0].position);
    let calm = test_emitter(EmissionShape::Sprayer);
    let mut particles = vec![Particle {
        velocity: [1.0, 0.0, 0.0],
        ..test_particle()
    }];
    calm.step(
        ParticleState::default(),
        &mut particles,
        dt,
        [0.0; 3],
        ParticleDeaths {
            ended: &mut ended,
            dies_at_rest: false,
        },
        None,
    );
    assert_eq!(
        particles[0].position,
        [0.5, 0.0, 0.0],
        "none without the movement"
    );
}

/// Halo 4's `muzzle_smoke` pushes from (-0.1, 0.1, 0) to the opposite
/// way. On Reach's and Halo 4's card that is a lerp, through nothing, so
/// a particle keeps a sound velocity. Halo 3's turn, whose single-precision
/// cosine stops just short of −1 for these ends (`slerped`), is the limit
/// `from · cos(t π)`, which a quarter of the way is not the lerp's, so the
/// card's lerp is what moves the particle here.
#[test]
fn reach_and_halo_4_lerp_opposite_accelerations_on_the_card() {
    let ends = [[-0.1, 0.1, 0.0], [0.1, -0.1, 0.0]];
    let acceleration = ParticleProperty {
        ends,
        ..ParticleProperty::fixed(0.25).unwrap()
    };
    let turned = acceleration.around(&ParticleState::default());
    let limit = std::f32::consts::FRAC_PI_4.cos();
    assert!(
        (turned[0] + 0.1 * limit).abs() < 1e-4 && (turned[1] - 0.1 * limit).abs() < 1e-4,
        "the turn's limit, not the lerp's (-0.05, 0.05, 0): {turned:?}"
    );
    let emitter = Emitter {
        card_lerps: true,
        acceleration,
        ..test_emitter(EmissionShape::Sprayer)
    };
    let mut particles = vec![Particle {
        velocity: [1.0, 0.0, 0.0],
        ..test_particle()
    }];
    let mut ended = Vec::new();
    emitter.step(
        ParticleState::default(),
        &mut particles,
        1.0,
        [0.0; 3],
        ParticleDeaths {
            ended: &mut ended,
            dies_at_rest: false,
        },
        None,
    );
    let [x, y, z] = particles[0].velocity;
    let near = (x - 0.95).abs() < 1e-6 && (y - 0.05).abs() < 1e-6 && z == 0.0;
    assert!(
        near,
        "a quarter of the way from one end to the other: {:?}",
        particles[0].velocity
    );
}

/// Reach's additive blends take `v_alt_exposure.y`, the rest
/// `v_exposure.x`, and multiply none; Halo 3's keep its own.
#[test]
fn reach_exposes_a_particle_by_its_blend() {
    assert_eq!(
        particle_exposure(Gen3Blend::Additive, true, true, 0.0),
        stops_alt_exposure(0.0)[1]
    );
    assert_eq!(
        particle_exposure(Gen3Blend::AddSrcTimesSrcAlpha, true, true, 0.0),
        stops_alt_exposure(0.0)[1]
    );
    assert_eq!(
        particle_exposure(Gen3Blend::AlphaBlend, true, true, 0.0),
        stops_exposure(0.0)[0]
    );
    assert_eq!(particle_exposure(Gen3Blend::Multiply, true, true, 0.0), 1.0);
    assert_eq!(
        particle_exposure(Gen3Blend::Additive, true, false, 0.0),
        FIXED_EXPOSURE
    );
    assert_eq!(
        particle_exposure(Gen3Blend::Additive, false, false, 0.0),
        1.0,
        "Halo 2's show as they are"
    );
}

/// The area screen effects' stops reach Reach's exposure and its
/// constant self-illumination, and not Halo 3's.
#[test]
fn the_stops_move_reachs_particle_exposure_alone() {
    assert_eq!(
        particle_exposure(Gen3Blend::Additive, true, true, 1.0),
        stops_alt_exposure(1.0)[1]
    );
    assert_ne!(stops_alt_exposure(1.0)[1], stops_alt_exposure(0.0)[1]);
    assert_eq!(
        particle_exposure(Gen3Blend::AlphaBlend, true, true, -1.0),
        stops_exposure(-1.0)[0]
    );
    assert_eq!(
        particle_exposure(Gen3Blend::Additive, true, false, 1.0),
        FIXED_EXPOSURE
    );
    let mut shader = SpriteShader::blank();
    shader.add = [1.0; 3];
    assert_eq!(shader.add(1.0), [FIXED_EXPOSURE; 3], "Halo 3's at the preview's V_ILLUM_EXPOSURE");
    assert_eq!(shader.add_at(1.0, Some(2.5)), [2.5; 3], "Halo 3's at a level view's V_ILLUM_EXPOSURE");
    shader.add_at_illum = true;
    assert_eq!(shader.add(0.0), [stops_alt_exposure(0.0)[1]; 3]);
    assert_eq!(shader.add(1.0), [stops_alt_exposure(1.0)[1]; 3]);
}

#[test]
fn the_cheap_shader_faces_the_screen_or_camera_or_lies_flat() {
    assert_eq!(
        cheap_billboard(Billboard::ScreenFacing),
        Billboard::ScreenFacing
    );
    assert_eq!(
        cheap_billboard(Billboard::CameraFacing),
        Billboard::CameraFacing
    );
    assert_eq!(cheap_billboard(Billboard::ScreenParallel), Billboard::World);
    assert_eq!(cheap_billboard(Billboard::LocalVertical), Billboard::World);
}

/// Halo 4 births a vertically authored sprite a three-quarter turn round,
/// so `parallel to direction` flames lie along their velocity, not across
/// the view; a random start wins, and nothing else turns.
#[test]
fn halo_4_vertical_sprites_start_three_quarters_round() {
    assert_eq!(starting_rotation(false, true, || 0.3), 0.75);
    assert_eq!(starting_rotation(true, true, || 0.3), 0.3);
    assert_eq!(starting_rotation(false, false, || 0.3), 0.0);
}

/// `DOUBLE_SPRITE_TEXCOORD`: the next frame when frames blend, else a
/// Reach plasma's sixteenth of seed 1 on.
#[test]
fn a_reach_plasma_reads_its_second_noise_a_seeded_number_of_frames_on() {
    assert_eq!(
        second_frame(2.5, false, true, 0.2),
        5.0,
        "floor(2.5) + floor(3.2)"
    );
    assert_eq!(
        second_frame(2.5, true, true, 0.2),
        3.5,
        "blending, the next"
    );
    assert_eq!(
        second_frame(2.5, false, false, 0.2),
        3.5,
        "not Reach's plasma"
    );
}

/// With `BLAM_TEST_HREK`: Reach's particle options read by name, and its
/// seeds handed out from the top.
#[test]
fn kit_reach_particles_read_their_own_options_and_seeds() {
    let Some(source) = kit_source(GameId::HaloReach) else {
        return;
    };
    let plasma = read_look(
        &crate::app::model_preview::load::TagReader::new(&source),
        "fx\\particles\\plasma\\plasma_blue_medium",
    )
    .unwrap();
    assert!(plasma.later_look && !plasma.cheap);
    assert_eq!(plasma.shader.albedo, ParticleAlbedo::Palette2dPlasma);
    assert!(plasma.shader.plasma_second_sprite);
    assert_eq!(plasma.shader.sphere_warp, Some(0.2));
    assert_eq!(plasma.shader.depth_fade, Some(0.25));
    assert_ne!(
        plasma.used_states & 1 << 25,
        0,
        "its first random took seed 8: {:#x}",
        plasma.used_states
    );
    let paper = read_look(
        &crate::app::model_preview::load::TagReader::new(&source),
        "fx\\particles\\models\\debris\\blowing_paper\\blowing_paper",
    )
    .unwrap();
    assert!(paper.shader.smooth_contrast().is_some());
    let shards = read_look(
        &crate::app::model_preview::load::TagReader::new(&source),
        "fx\\particles\\models\\weapons\\needler_shards\\needler_shards",
    )
    .unwrap();
    assert!(
        shards.cheap
            && shards.shader.sphere_warp.is_none()
            && shards.shader.smooth_contrast().is_none()
    );
}

/// With `BLAM_TEST_HREK`: a Reach distortion that authors no
/// `distortion_scale` takes `specialized_rendering_distortion`'s default of
/// 2 through the resolver, as the built shader does, not a hard-coded 1
/// (WP19-b-S4-03).
#[test]
fn kit_reach_unauthored_distortion_scale_takes_its_option_default() {
    let Some(source) = kit_source(GameId::HaloReach) else {
        return;
    };
    let ring = read_look(
        &crate::app::model_preview::load::TagReader::new(&source),
        "fx\\particles\\distortion\\distortion_ring",
    )
    .unwrap();
    assert_eq!(ring.shader.distortion, Some(2.0));
}

/// With `BLAM_TEST_HREK`: `fly_swarm` emits from a plane flattened by its
/// axis scale, with turbulence, on the card.
#[test]
fn kit_reach_swarm_emits_from_a_flattened_plane_with_turbulence() {
    let Some(source) = kit_source(GameId::HaloReach) else {
        return;
    };
    let path = "fx\\fx_library\\ambient\\nature\\bug_swarm\\fly_swarm";
    let effect = load_referenced_tag_from_source(&source, path, "effect", *b"effe").unwrap();
    let systems = elements(effect.root(), "events")
        .into_iter()
        .flat_map(|event| elements(event, "particle systems"));
    let parts = systems.filter_map(|system| {
        read_system_parts(
            &crate::app::model_preview::load::TagReader::new(&source),
            system,
        )
    });
    let emitters: Vec<_> = parts.flat_map(|parts| parts.emitters).collect();
    let plane = emitters
        .iter()
        .find(|emitter| emitter.shape == EmissionShape::Plane)
        .expect("a plane emitter");
    assert_eq!(plane.axis_scale, [0.0, 2.0, 2.0]);
    assert_eq!(plane.update, ParticleUpdate::Gpu);
    let turbulence = plane.turbulence.as_ref().expect("its turbulence");
    assert!(turbulence.image.width > 0 && turbulence.image.whole());
}

/// A negative starting frame counts back from the end on any sprite count,
/// not only on a power of two where a wrapped cast happens to agree.
#[test]
fn a_negative_starting_frame_counts_back_from_the_last_sprite() {
    assert_eq!(look::starting_sprite(3, -0.25, 3), 2);
    assert_eq!(look::starting_sprite(3, 0.5, 3), 1);
    assert_eq!(look::starting_sprite(3, 1.0, 3), 0);
    assert_eq!(look::starting_sprite(2, 0.75, 3), 1);
}

/// A resting particle's velocity does not keep growing under its emitter's
/// self-acceleration, though it never moves again.
#[test]
fn a_resting_particle_gathers_no_velocity_from_its_acceleration() {
    let emitter = Emitter {
        update: ParticleUpdate::Cpu,
        acceleration: ParticleProperty::fixed_vector([0.0, 0.0, -9.0]).unwrap(),
        ..test_emitter(EmissionShape::Sprayer)
    };
    let particle = Particle {
        resting: true,
        velocity: [0.0, 0.0, 0.001],
        ..test_particle()
    };
    let (mut particles, mut ended) = (vec![particle], Vec::new());
    for _ in 0..3 {
        emitter.step(
            ParticleState::default(),
            &mut particles,
            1.0 / 60.0,
            [0.0; 3],
            ParticleDeaths {
                ended: &mut ended,
                dies_at_rest: false,
            },
            None,
        );
    }
    assert_eq!(particles[0].velocity, [0.0, 0.0, 0.001]);
    assert_eq!(particles[0].position, [0.0; 3]);
}

/// A system with 256 or more emitters still gives each particle its own id.
#[test]
fn particles_of_emitters_256_apart_have_their_own_ids() {
    assert_ne!(sim::particle_id(1, 0), sim::particle_id(0, 256));
    assert_ne!(sim::particle_id(2, 3), sim::particle_id(1, 259));
    assert_eq!(sim::particle_id(1, 4), sim::particle_id(1, 4));
}

/// A persistent emitter's particle that the collider killed (age set to 1)
/// dies, rather than having its age wrapped back round.
#[test]
fn a_killed_particle_of_a_persistent_emitter_stays_dead() {
    let emitter = Emitter {
        update: ParticleUpdate::Cpu,
        persistent: true,
        ..test_emitter(EmissionShape::Sprayer)
    };
    let living = Particle {
        age: 0.95,
        inverse_lifespan: 6.0,
        ..test_particle()
    };
    let killed = Particle {
        id: 2,
        age: 1.0,
        ..test_particle()
    };
    let (mut particles, mut ended) = (vec![living, killed], Vec::new());
    emitter.step(
        ParticleState::default(),
        &mut particles,
        1.0 / 60.0,
        [0.0; 3],
        ParticleDeaths {
            ended: &mut ended,
            dies_at_rest: false,
        },
        None,
    );
    assert_eq!(particles.len(), 1, "the killed one ends");
    assert_eq!(particles[0].id, 1);
    assert!(particles[0].age < 0.1, "the living one wraps: {}", particles[0].age);
    assert_eq!(ended.len(), 1);
}

/// WP19-b-S3-02: once a system stops emitting, the state its live particles
/// step by and are drawn by is one and the same, and keeps the location's
/// seed, its LOD and the effect's B scale (none of them drop to 0).
#[test]
fn a_resting_location_keeps_its_seed_lod_and_effect_b() {
    let mut system = ParticleSystem::for_test(0, "power", vec![]);
    system.location_seed = 0.75;
    system.secondary_by = "heat".to_owned();
    let values = FunctionValues::from([("power".to_owned(), 0.0), ("heat".to_owned(), 0.5)]);
    let origin = [3.0, 0.0, 0.0];
    // Effect A is off, so the system does not emit at all.
    assert!(system_state(&system, Some(&values), 1.0, 1.0).is_none());
    let rest = resting_state(&system, Some(&values), None, (origin, [0.0; 3]), 1.0, 1.0);
    assert_eq!(rest.location_seed, 0.75);
    assert_eq!(rest.effect_b, 0.5);
    assert_eq!(rest.effect_a, 0.0);
    assert_eq!(rest.lod, 1.0, "no LOD block reads whole");
    assert_eq!(
        format!("{:?}", system.location_state((origin, None), Some(&values), [0.0; 3], 1.0, 0.0)),
        format!("{rest:?}"),
        "the draw reads what the update steps by"
    );
}

/// WP19b-S1-03: a child run is drawn by the effect A it was made with and,
/// carried, by its age over the particle's lifespan, as it is stepped.
#[test]
fn a_child_run_is_drawn_by_its_own_effect_a_and_age() {
    let mut system = ParticleSystem::for_test(0, "", vec![]);
    system.child = true;
    let slow = RunTerms {
        effect_a: 0.25,
        lifetime: None,
    };
    let drawn = system.location_state(([0.0; 3], Some(slow)), None, [0.0; 3], 3.0, 1.0);
    assert_eq!(drawn.effect_a, 0.25, "a slow death's spark, not full");
    let own = system.location_state(([0.0; 3], None), None, [0.0; 3], 3.0, 1.0);
    assert_eq!(own.effect_a, 1.0);
    let carried = RunTerms {
        effect_a: 0.5,
        lifetime: Some(4.0),
    };
    let drawn = system.location_state(([0.0; 3], Some(carried)), None, [0.0; 3], 3.0, 1.0);
    assert_eq!((drawn.effect_a, drawn.system_age), (0.5, 0.5));
    let late = system.location_state(([0.0; 3], Some(carried)), None, [0.0; 3], 9.0, 1.0);
    assert_eq!(late.system_age, 1.0, "held at the end of its lifespan");
}

/// WP19-b-S5-01 (Halo 3, ODST, Reach): a system's four seeds are four
/// consecutive draws of one stream seeded by its system seed, each location's
/// seed the next draw as a byte over 255, and the system seed is drawn from
/// the effect's stream in block order.
#[test]
fn a_systems_seeds_are_consecutive_draws_of_its_own_stream() {
    let mut expected = Random(12_345);
    let draws: Vec<f32> = (0..7).map(|_| expected.next()).collect();
    let (seeds, location_seed, mut stream) = system_stream(12_345, 0);
    assert_eq!(seeds, [draws[0], draws[1], draws[2], draws[3]]);
    let byte = |draw: f32| f32::from((draw * 65_535.0) as i64 as u8) / 255.0;
    assert_eq!(location_seed, byte(draws[4]));
    assert_eq!(stream.next(), draws[5], "the particles draw on from there");
    let (_, second, _) = system_stream(12_345, 1);
    assert_eq!(second, byte(draws[5]), "the second location's is the draw after");
    let mut effect = Random(7);
    let mut check = Random(7);
    let first = system_seed_from(&mut effect);
    assert_eq!(first, (check.next() * 4_294_967_295.0) as u32);
    assert_ne!(system_seed_from(&mut effect), first, "the next system draws on");
    // The field hands a streamed system's emitters those four seeds.
    let mut system = ParticleSystem::for_test(0, "", vec![Arc::new(test_emitter(EmissionShape::Sprayer))]);
    system.seeding = SystemSeeding::Stream {
        system_seed: 12_345,
        location: 0,
        locations: 1,
        synchronized: None,
    };
    let mut field = ParticleField::default();
    let mut onsets = EffectOnsets::default();
    field.advance(
        &[Arc::new(system)],
        |_| None,
        &mut onsets,
        SimFrame { bones: None, eye: [0.0; 3], time: 0.5, load: 0 },
        -1.0,
    );
    assert_eq!(field.running[0][0].system_seeds, seeds);
}

/// WP19-b-S5-01: the shapes up to `custom points` draw from the system's
/// stream, Reach's volumes from the local generator, each only what the
/// game's `initialize_particle` draws.
#[test]
fn a_shape_draws_from_the_generator_the_game_does() {
    let drawn = |shape: EmissionShape| {
        let (mut system, mut local) = (Random(11), Random(23));
        emit(
            shape,
            2.0,
            30.0,
            false,
            ShapeDraws::Split {
                system: &mut system,
                local: &mut local,
            },
        );
        // How many steps take the generator from `start` to where it ended.
        let count = |start: u32, end: Random| {
            let mut state = start;
            (0..16).find(|_| {
                let there = state == end.0;
                state = crate::app::model_preview::common::random::lcg_step(state);
                there
            })
        };
        (count(11, system), count(23, local))
    };
    assert_eq!(drawn(EmissionShape::Sprayer), (Some(2), Some(0)), "turn, then cone");
    assert_eq!(drawn(EmissionShape::Disc), (Some(1), Some(0)));
    assert_eq!(drawn(EmissionShape::Globe), (Some(2), Some(0)), "a direction and no turn");
    assert_eq!(drawn(EmissionShape::Halo), (Some(4), Some(0)));
    assert_eq!(drawn(EmissionShape::Line), (Some(3), Some(0)));
    assert_eq!(drawn(EmissionShape::UnweightedLine), (Some(2), Some(1)), "its radius is local");
    assert_eq!(drawn(EmissionShape::ImpactContour), (Some(3), Some(0)));
    assert_eq!(drawn(EmissionShape::ImpactArea), (Some(3), Some(0)), "one turn, two spreads");
    assert_eq!(drawn(EmissionShape::Breakable), (Some(0), Some(0)));
    assert_eq!(drawn(EmissionShape::Cube), (Some(0), Some(3)));
    assert_eq!(drawn(EmissionShape::Cylinder), (Some(0), Some(3)));
    assert_eq!(drawn(EmissionShape::Plane), (Some(0), Some(3)));
}

/// WP19-b-S5-01: an impact contour's first low bit picks the side its
/// velocity leans to, its second the sign.
#[test]
fn an_impact_contour_picks_its_side_then_its_sign_by_low_bits() {
    for seed in 0..64 {
        let mut bits = Random(seed);
        let (vertical, negative) = (bits.bits() & 1 == 0, bits.bits() & 1 != 0);
        let (_, velocity) = emit(EmissionShape::ImpactContour, 0.0, 90.0, false, &mut Random(seed));
        let sign = if negative { -1.0 } else { 1.0 };
        let expected = if vertical { [0.0, sign, 0.0] } else { [0.0, 0.0, sign] };
        for axis in 0..3 {
            assert!((velocity[axis] - expected[axis]).abs() < 1e-6, "seed {seed}: {velocity:?}");
        }
    }
}

/// WP19-b-S5-01: a cone axis draws its turn before its cone.
#[test]
fn a_cone_axis_draws_its_turn_first() {
    let mut draws = Random(31);
    let turn = draws.range(0.0, std::f32::consts::TAU);
    let cone = draws.range(0.0, 40f32.to_radians());
    let axis = ParticleAxis::Cone.pick(0, 40.0, &mut Random(31));
    assert_eq!(axis, [cone.cos(), turn.sin() * cone.sin(), turn.cos() * cone.sin()]);
}

/// WP19-b-S5-01: a streamed system's later locations draw from its first
/// location's stream; another system, or another read of the same one, keeps
/// its own.
#[test]
fn a_systems_locations_share_one_stream() {
    let emitters = vec![Arc::new(test_emitter(EmissionShape::Sprayer))];
    let at = |location: u32, look: &Arc<ParticleLook>| {
        let mut system = ParticleSystem::for_test(0, "", emitters.clone());
        system.look = Arc::clone(look);
        system.seeding = SystemSeeding::Stream {
            system_seed: 99,
            location,
            locations: 2,
            synchronized: None,
        };
        Arc::new(system)
    };
    let (look, other) = (Arc::new(ParticleLook::for_test()), Arc::new(ParticleLook::for_test()));
    let systems = [at(0, &look), at(1, &look), at(0, &other), at(1, &other)];
    assert_eq!(stream_owners(&systems), [0, 0, 2, 2]);
    let unshared = [at(1, &look)];
    assert_eq!(stream_owners(&unshared), [0], "no first location: its own");
}

/// WP19-b-S5-01: under `use synchronized random seed` the stream is the
/// effect's synchronized value plus the game's ticks.
#[test]
fn a_synchronized_stream_is_its_value_plus_the_ticks() {
    let synchronized = Synchronized(1_000);
    assert_eq!(synchronized.stream_at(2.0).0, 1_060);
    assert_eq!(synchronized.stream_at(-1.0).0, 1_000, "no ticks before the start");
    assert_ne!(Synchronized::of_effect(1), Synchronized::of_effect(2));
}

/// A system of `emitters` that emits `rate` a second, each particle living
/// `lifespan`, for a field test that needs no kit.
fn test_system(object: u8, rate: f32, lifespan: f32) -> ParticleSystem {
    let emitter = Emitter {
        rate: ParticleProperty::fixed(rate).unwrap(),
        lifespan: ParticleProperty::fixed(lifespan).unwrap(),
        ..test_emitter(EmissionShape::Sprayer)
    };
    ParticleSystem::for_test(object, "", vec![Arc::new(emitter)])
}

/// F15-TURF: each pass of a looping event restarts its systems
/// (`effect_start_event` → `process_restart_event` →
/// `c_particle_system::restart`), so an emitter of starting count alone
/// bursts again on every pass: s3d_turf's sparks (`sparks_large`, one
/// event of 0.5–3.5 s, a starting count of 30–45 and no rate). Ten sparks
/// living 0.4 s on a 1 s event: in flight 0.2 s into a pass; control:
/// none 0.7 s into it, the last burst over.
#[test]
fn a_looping_event_bursts_its_starting_count_every_pass() {
    let emitter = Emitter {
        starting: ParticleProperty::fixed(10.0).unwrap(),
        lifespan: ParticleProperty::fixed(0.4).unwrap(),
        ..test_emitter(EmissionShape::Sprayer)
    };
    let mut system = ParticleSystem::for_test(0, "", vec![Arc::new(emitter)]);
    system.times = Arc::new(crate::app::model_preview::effects::EffectTimes::of_events(&[([0.0; 2], [1.0; 2])], false));
    let system = Arc::new(system);
    let at = |time: f32| {
        let mut field = ParticleField::default();
        let mut onsets = EffectOnsets::default();
        for frame in 1..=(time * 60.0).round() as usize {
            field.advance(
                std::slice::from_ref(&system),
                |_| None,
                &mut onsets,
                SimFrame { bones: None, eye: [0.0, -10.0, 0.0], time: frame as f32 / 60.0, load: 0 },
                -1.0,
            );
        }
        in_flight(&field, 0)
    };
    assert_eq!(at(5.2), 10, "the fifth pass's burst is in flight");
    assert_eq!(at(5.7), 0, "control: the burst is over before the next pass");
}

/// F15-TURF: s3d_turf's steam (`steam_slow_heavy_large`, whose
/// self-acceleration runs between opposite ends) run a frame at a time from
/// rest stays finite and in flight; at the first NaN it prints the
/// particle and the emitter's terms at it, and fails. (Before
/// [`slerped`] took the cosine of the shader's normalized ends, it came out
/// at exactly −1 and every particle was NaN from frame 1.)
#[test]
fn s3d_turf_steam_probe() {
    use crate::app::model_preview::next::effects::scenery::EffectSceneryLoader;
    use blam_sim::objects::object_placement::CreationOptions;
    use blam_sim::scenario::scenario_zone_state::level_load;
    use crate::app::model_preview::next::level::provider::SourceProvider;
    let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
    let file = tags.join("levels/multi/s3d_turf/s3d_turf.scenario");
    if !file.exists() {
        crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
        return;
    }
    let definitions = crate::core::bundled::locate_definitions_root();
    let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
    let level = level_load(&mut provider, "levels\\multi\\s3d_turf\\s3d_turf", None, &CreationOptions::default()).expect("s3d_turf loads");
    let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
    let mut loader = EffectSceneryLoader::new(&source, GameId::Halo3);
    let set = loader.sets(&level, 2.0, None).into_iter().find(|set| set.name.contains("steam_slow_heavy_large")).expect("a steam set");
    let system = Arc::clone(&set.systems()[0]);
    let mut field = ParticleField::default();
    let mut onsets = EffectOnsets::default();
    for frame in 1..=240 {
        field.advance(std::slice::from_ref(&system), |_| None, &mut onsets, SimFrame { bones: None, eye: [0.0, 0.0, 5.0], time: frame as f32 / 60.0, load: 0 }, -10.0);
        for run in &field.running[0] {
            if let Some(particle) = run.particles.iter().find(|p| p.position.iter().chain(&p.velocity).any(|v| !v.is_finite()) || !p.age.is_finite()) {
                let emitter = &system.emitters[0];
                let state = particle.state(ParticleState::default());
                println!("frame {frame}: place {:?} velocity {:?} age {} inverse lifespan {} seeds {:?}", particle.position, particle.velocity, particle.age, particle.inverse_lifespan, particle.seeds);
                println!("  size {} scale {} aspect {} alpha {}", emitter.size.scalar(&state), emitter.scale.scalar(&state), system.look.aspect.scalar(&state), emitter.alpha.scalar(&state));
                println!("  radius {} angle {} speed {} offset {:?} direction {:?} acceleration {:?}", emitter.radius.scalar(&state), emitter.angle.scalar(&state), emitter.speed.scalar(&state), emitter.offset.vector(&state), emitter.direction.around(&state), emitter.acceleration.vector(&state));
                println!("  controllers {:?}", emitter.controllers);
                if let Some(physics) = &emitter.physics {
                    let read = |p: &Option<ParticleProperty>| p.as_ref().map(|p| p.scalar(&state));
                    println!("  physics gravity {:?} air friction {:?} rotational friction {:?}", read(&physics.gravity), read(&physics.air_friction), read(&physics.rotational_friction));
                }
                if let Some(collider) = &emitter.collider {
                    println!("  collider {collider:?}");
                }
                panic!("a NaN particle");
            }
        }
    }
    let live: usize = field.running[0].iter().map(|run| run.particles.len()).sum();
    let first = field.running[0].iter().flat_map(|run| run.particles.first()).next().map(|p| (p.position, p.velocity, p.age));
    println!("no NaN in 240 frames: {live} live, first {first:?}");
    assert!(live > 0, "the steam is in flight");
    if let Some(particle) = field.running[0].iter().flat_map(|run| run.particles.first()).next() {
        let emitter = &system.emitters[0];
        let state = particle.state(ParticleState::default());
        println!("  size {} scale {} aspect {} alpha {}", emitter.size.scalar(&state), emitter.scale.scalar(&state), system.look.aspect.scalar(&state), emitter.alpha.scalar(&state));
    }
}

/// What a field's system `index` has in flight.
fn in_flight(field: &ParticleField, index: usize) -> usize {
    field.running[index].iter().map(|run| run.particles.len()).sum()
}

/// WP19b-14: a parent's births each start a run of the child system it
/// names, every run at its particle, and no more runs than the game's limit.
#[test]
fn a_birth_starts_a_run_of_its_child_system() {
    let mut parent = test_system(0, 30.0, 2.0);
    parent.attached = vec![(ParticleTrigger::Birth, 1)];
    let mut child = test_system(0, 10.0, 1.0);
    child.child = true;
    let systems = vec![Arc::new(parent), Arc::new(child)];
    let mut field = ParticleField::default();
    let mut onsets = EffectOnsets::default();
    field.advance(
        &systems,
        |_| None,
        &mut onsets,
        SimFrame { bones: None, eye: [0.0; 3], time: 0.5, load: 0 },
        -1.0,
    );
    assert!(in_flight(&field, 0) > 0, "the parent emits");
    let runs = &field.instances[1];
    assert!(!runs.is_empty(), "its births start runs of the child");
    assert!(runs.len() <= 320, "`particle_block.h`'s limit on runs");
    assert!(field.instances[0].is_empty(), "a parent system has no runs of its own");
    assert!(
        runs.iter().any(|run| run.running.iter().any(|running| !running.particles.is_empty())),
        "the runs emit"
    );
}

/// WP19b-04 and WP19b-14: a list swapped for another of the same length in
/// the same load starts afresh rather than running the old emitters on.
#[test]
fn a_same_length_swap_starts_the_field_afresh() {
    let mut field = ParticleField::default();
    let mut onsets = EffectOnsets::default();
    let frame = |time: f32| SimFrame { bones: None, eye: [0.0; 3], time, load: 7 };
    let emitting = vec![Arc::new(test_system(0, 60.0, 2.0))];
    field.advance(&emitting, |_| None, &mut onsets, frame(0.5), -1.0);
    assert!(in_flight(&field, 0) > 0);
    let still = vec![Arc::new(test_system(0, 0.0, 2.0))];
    field.advance(&still, |_| None, &mut onsets, frame(0.5 + 1.0 / 60.0), -1.0);
    assert_eq!(in_flight(&field, 0), 0, "the old system's particles ran on");
}

/// With `BLAM_TEST_HREK`: a particle whose model will not read still draws,
/// as quads, and says why in the load's notes (WP19b-12).
#[test]
fn kit_a_particle_whose_model_is_missing_draws_as_quads_and_notes_why() {
    let Some(source) = kit_source(GameId::HaloReach) else {
        return;
    };
    let path = "fx\\particles\\models\\debris\\blowing_paper\\blowing_paper";
    let kit = crate::app::model_preview::load::TagReader::new(&source);
    let read = kit.load(path, "particle", *b"prt3").unwrap();
    drop(kit);
    let Ok(mut tag) = Arc::try_unwrap(read) else {
        panic!("the particle is held only here");
    };
    assert!(
        tag.root().read_tag_ref_path("Model").is_some_and(|model| !model.is_empty()),
        "the kit particle has a model"
    );
    tag.root_mut()
        .field_path_mut("Model")
        .unwrap()
        .set(blam_tags::TagFieldData::TagReference(blam_tags::TagReferenceData {
            group_tag_and_name: Some((
                u32::from_be_bytes(*b"pmdf"),
                "fx\\particles\\models\\missing\\missing".to_owned(),
            )),
        }))
        .unwrap();
    let reader = crate::app::model_preview::load::TagReader::new(&source);
    reader.seed(path, "particle", *b"prt3", Arc::new(tag));
    let look = read_look(&reader, path).expect("the particle was dropped");
    assert!(look.model.is_none(), "a missing model drew as a model");
    let notes = reader.take_notes();
    assert!(
        notes
            .iter()
            .any(|note| note.contains("fx\\particles\\models\\missing\\missing") && note.contains("quads")),
        "no note says the model was not read: {notes:?}"
    );
}

/// A system that draws: whole alpha, one frame, its near fade open from
/// where [`side_view`] stands, and `material` its own when given.
fn drawing_system(material: Option<Arc<dyn ParticleMaterial>>) -> ParticleSystem {
    let emitter = Emitter {
        rate: ParticleProperty::fixed(60.0).unwrap(),
        lifespan: ParticleProperty::fixed(2.0).unwrap(),
        alpha: ParticleProperty::fixed(1.0).unwrap(),
        size: ParticleProperty::fixed(1.0).unwrap(),
        scale: ParticleProperty::fixed(1.0).unwrap(),
        ..test_emitter(EmissionShape::Sprayer)
    };
    let look = ParticleLook {
        frames: vec![[0.0, 0.0, 1.0, 1.0]],
        material,
        ..ParticleLook::for_test()
    };
    let mut system = ParticleSystem::for_test(0, "", vec![Arc::new(emitter)]);
    system.look = Arc::new(look);
    system.near_range = 1.0;
    system
}

/// Ten units back from the origin, looking at it.
fn side_view() -> ViewFrame {
    ViewFrame {
        eye: [0.0, -10.0, 0.0],
        forward: [0.0, 1.0, 0.0],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
    }
}

/// A field run half a second on `system`.
fn advanced(system: &Arc<ParticleSystem>) -> ParticleField {
    let mut field = ParticleField::default();
    let mut onsets = EffectOnsets::default();
    field.advance(
        std::slice::from_ref(system),
        |_| None,
        &mut onsets,
        SimFrame { bones: None, eye: [0.0, -10.0, 0.0], time: 0.5, load: 0 },
        -1.0,
    );
    field
}

/// WP19b-14: `vertices_at` lays two triangles, six corners, for each live
/// particle, and none for a wholly transparent one or a system with a
/// material of its own.
#[test]
fn each_live_particle_draws_six_corners() {
    let system = Arc::new(drawing_system(None));
    let field = advanced(&system);
    let live = in_flight(&field, 0);
    assert!(live > 0, "the system emits");
    let lighting = [[0.0; 4]; 10];
    let view = side_view();
    let draw = ParticleDraw {
        values: None,
        bones: None,
        view: &view,
        lighting: &lighting,
        time: 0.5,
        onset: 0.0,
        stops: 0.0,
    };
    assert_eq!(field.vertices(0, &system, draw).len(), 6 * live);
    let mut clear = drawing_system(None);
    clear.look = Arc::new(ParticleLook {
        alpha: ParticleProperty::fixed(0.0).unwrap(),
        frames: vec![[0.0, 0.0, 1.0, 1.0]],
        ..ParticleLook::for_test()
    });
    assert!(field.vertices(0, &clear, draw).is_empty(), "a transparent particle drew");
    let own = drawing_system(Some(Arc::new(TestMaterial)));
    assert!(field.vertices(0, &own, draw).is_empty(), "a material's system drew quads");
}

/// F15-LIFT: the near fade is the vertex shader's, per corner
/// (`particle_render_hlsl`: `depth= dot(Camera_Forward, position -
/// Camera_Position)` of the corner, `saturate(m_near_range * (depth -
/// m_near_cutoff))`). A world-flat quad seen edge-on along its plane spans
/// depths; with the cutoff at its middle its far corners show and its near
/// ones are clear (control: the same quads with the cutoff far behind the
/// eye are whole at every corner). Drawn by the particle's middle, every
/// corner of a quad would fade alike.
#[test]
fn the_near_fade_is_per_corner() {
    let flat = |cutoff: f32| {
        let mut system = drawing_system(None);
        // A unit quad about its particle (`for_test`'s corner and aspect are
        // nothing: a point).
        system.look = Arc::new(ParticleLook {
            frames: vec![[0.0, 0.0, 1.0, 1.0]],
            corner: [-0.5, -0.5, 1.0, 1.0],
            aspect: ParticleProperty::fixed(1.0).unwrap(),
            billboard: Billboard::World,
            ..ParticleLook::for_test()
        });
        system.near_cutoff = cutoff;
        Arc::new(system)
    };
    let system = flat(-100.0);
    let field = advanced(&system);
    assert!(in_flight(&field, 0) > 0, "the system emits");
    let lighting = [[0.0; 4]; 10];
    let view = side_view();
    let draw = ParticleDraw { values: None, bones: None, view: &view, lighting: &lighting, time: 0.5, onset: 0.0, stops: 0.0 };
    let depth = |corner: &ParticleCorner| dot(view.forward, minus(corner.place, view.eye));
    let whole = field.vertices(0, &system, draw);
    assert!(!whole.is_empty());
    let base = whole[0].color[3];
    assert!(base > 0.0 && whole.iter().all(|corner| corner.color[3] == base), "control: the same alpha at every corner");
    let quad = &whole[..6];
    let middle = quad.iter().map(depth).sum::<f32>() / 6.0;
    let (nearest, farthest) = quad.iter().map(depth).fold((f32::MAX, f32::MIN), |(a, b), d| (a.min(d), b.max(d)));
    assert!(farthest - nearest > 0.1, "the quad spans depths: {nearest}..{farthest}");
    let faded = field.vertices(0, &flat(middle), draw);
    assert_eq!(faded.len(), whole.len());
    for corner in &faded {
        let expected = base * (depth(corner) - middle).clamp(0.0, 1.0);
        assert!((corner.color[3] - expected).abs() < 1e-4, "corner at depth {} has alpha {}, the shader's {expected}", depth(corner), corner.color[3]);
    }
    let first = &faded[..6];
    assert!(first.iter().any(|corner| corner.color[3] == 0.0) && first.iter().any(|corner| corner.color[3] > 0.0), "one quad, clear near and showing far");
}

/// A material of no game's, for a system that draws through its own.
#[derive(Debug)]
struct TestMaterial;

impl ParticleMaterial for TestMaterial {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// WP19b-14: `live_emitters` hands a system with its own material every
/// live particle, in one emitter at its location, its colour's alpha
/// whole; a system without one gets none (its quads draw instead).
#[test]
fn a_material_system_hands_over_every_live_particle() {
    let system = Arc::new(drawing_system(Some(Arc::new(TestMaterial))));
    let field = advanced(&system);
    let live = in_flight(&field, 0);
    assert!(live > 0, "the system emits");
    let view = side_view();
    let frame = LiveFrame { values: None, bones: None, view: &view, time: 0.5, onset: 0.0 };
    let emitters = field.live_emitters(0, &system, frame);
    assert_eq!(emitters.len(), 1, "one emitter at one location");
    assert_eq!(emitters[0].particles.len(), live);
    assert!(emitters[0].particles.iter().all(|particle| particle.color[3] == 1.0));
    assert_eq!(emitters[0].to_world[3], [0.0; 3], "at the system's own place");
    assert!(field.live_emitters(0, &drawing_system(None), frame).is_empty());
}

/// WP19-a-S4-03: on a node turned a quarter about up and moved to x 5, a
/// system follows the node's place and turn; a world-oriented one on an
/// attached object's marker keeps its axes; one on a Reach object's own
/// marker (anchored at its node's bind origin) also keeps its offset from
/// where that origin goes.
#[test]
fn a_world_oriented_system_on_its_own_marker_moves_by_the_node_origin() {
    use crate::app::model_preview::common::view::PartFollow;
    let bones: [[f32; 4]; 3] = [[0.0, -1.0, 0.0, 5.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let mut system = ParticleSystem::for_test(0, "", Vec::new());
    system.position = [1.0, 2.0, 0.0];
    let (place, axes) = super::sim::location(&system, Some(&bones));
    assert_eq!((place, axes[0]), ([3.0, 1.0, 0.0], [0.0, 1.0, 0.0]));
    system.follow = PartFollow::World { anchor: None };
    let (place, axes) = super::sim::location(&system, Some(&bones));
    assert_eq!((place, axes[0]), ([3.0, 1.0, 0.0], [1.0, 0.0, 0.0]));
    system.follow = PartFollow::World {
        anchor: Some([1.0, 0.0, 0.0]),
    };
    let (place, axes) = super::sim::location(&system, Some(&bones));
    assert_eq!((place, axes[0]), ([5.0, 3.0, 0.0], [1.0, 0.0, 0.0]));
}

/// s3d_turf's `sparks_large` (placement 628) hangs upside down under its
/// overhang: the placement's up is (-0.29, 0.56, -0.78). Its sparks are a
/// `world` system with `impact_sparks` physics (gravity 1.2, air friction
/// 1.5), run in the placement's space. The game pulls them down the world's
/// z (`update_particles_physics`: `m_velocity.k -= g·dt·scale`, then the
/// velocity loses `saturate(friction·dt)`; `particle_update.hlsl` moves
/// first, then accelerates), so a spark thrown along the placement's
/// forward at 3.5 units a second falls the whole way. Both paths, the
/// processor's and the card's, are run here in the placement's space with
/// the world's directions ([`FieldWorld`]) and turned into the world, and
/// match the game's sums done in the world. Control: the old field, which
/// pulled down the placement's own z, has the spark fall a little and then
/// rise (the user's "fall down a bit then float upwards").
#[test]
fn an_upturned_placements_world_sparks_fall_down_the_world() {
    use crate::app::model_preview::next::effects::systems::field_world_of;
    use crate::app::model_preview::next::scene::bounds::transform_vector;
    let transform = [
        0.9364663, 0.33423495, -0.10638564, 0.20005822, -0.75809395, -0.62070143, -0.2881104,
        0.55998266, -0.7767959, 10.702675, -4.1337395, 5.98931,
    ];
    let (gravity, friction, dt) = (1.2_f32, 1.5_f32, 1.0 / 60.0);
    let world_velocity = [0.9364663, 0.33423495, -0.10638564].map(|axis| axis * 3.5);
    let inverse = crate::app::model_preview::next::effects::systems::affine_inverse(&transform);
    let field_velocity = transform_vector(&inverse, world_velocity);
    let physics = || ParticlePhysics {
        gravity: ParticleProperty::fixed(gravity),
        air_friction: ParticleProperty::fixed(friction),
        rotational_friction: ParticleProperty::fixed(0.0),
    };
    // The game's sums, in the world: each step's height.
    let game = |card: bool| -> Vec<f32> {
        let (mut place, mut velocity) = ([0.0_f32; 3], world_velocity);
        let mut heights = Vec::new();
        for _ in 0..60 {
            if card {
                place = std::array::from_fn(|axis| place[axis] + velocity[axis] * dt);
            }
            velocity[2] -= GRAVITY * gravity * dt;
            let keep = 1.0 - (friction * dt).clamp(0.0, 1.0);
            velocity = velocity.map(|axis| axis * keep);
            if !card {
                place = std::array::from_fn(|axis| place[axis] + velocity[axis] * dt);
            }
            heights.push(place[2]);
        }
        heights
    };
    let ours = |card: bool, world: FieldWorld| -> Vec<f32> {
        let emitter = Emitter {
            update: if card { ParticleUpdate::Gpu } else { ParticleUpdate::Cpu },
            controllers: vec![ParticleController::Physics],
            physics: Some(physics()),
            ..test_emitter(EmissionShape::Sprayer)
        };
        let mut particles = vec![Particle { velocity: field_velocity, ..test_particle() }];
        let mut ended = Vec::new();
        let mut heights = Vec::new();
        for _ in 0..60 {
            emitter.step_in(
                ParticleState::default(),
                &mut particles,
                (dt, world),
                [0.0; 3],
                ParticleDeaths { ended: &mut ended, dies_at_rest: false },
                None,
            );
            heights.push(transform_vector(&transform, particles[0].position)[2]);
        }
        heights
    };
    for card in [false, true] {
        let (game, fixed, old) = (game(card), ours(card, field_world_of(&transform)), ours(card, FieldWorld::default()));
        println!("card {card}: after 1 s the game's height {:.3}, ours {:.3}, the old field's {:.3}", game[59], fixed[59], old[59]);
        for (step, (game, fixed)) in game.iter().zip(&fixed).enumerate() {
            assert!((game - fixed).abs() < 1e-3, "card {card}, step {step}: game {game}, ours {fixed}");
        }
        assert!(game.windows(2).all(|pair| pair[1] < pair[0]), "card {card}: the game's spark only falls");
        // Control: down the placement's z, the spark turns and climbs.
        let lowest = old.iter().copied().fold(f32::MAX, f32::min);
        assert!(old[59] > lowest + 0.2, "card {card}: the old field's spark rises from {lowest} to {}", old[59]);
        assert!(old[59] - game[59] > 1.0, "card {card}: old {} against the game's {}", old[59], game[59]);
    }
}

/// s3d_turf's waterpipe drips (placement 640, leaning 6 degrees: its up is
/// (0.07, -0.07, 0.99)) fall 4.8 units to the `waterfall_end_small` splash
/// placed straight below (639, within a centimetre across). A drip let go
/// at rest falls straight down the world under the game's gravity; down the
/// placement's own z (the old field) it lands a third of a unit off to the
/// side, as the user saw the streams slant past their splashes.
#[test]
fn a_leaning_placements_drips_land_straight_below() {
    use crate::app::model_preview::next::effects::systems::{affine_inverse, field_world_of};
    use crate::app::model_preview::next::scene::bounds::transform_point;
    let transform = [
        -0.3919189, 0.9151457, 0.09438217, -0.91737473, -0.396483, 0.034998164, 0.06944934,
        -0.07286737, 0.9949207, 10.333533, -5.2124267, 4.84061,
    ];
    let splash = [10.328432_f32, -5.2032256];
    let emitter = Emitter {
        update: ParticleUpdate::Gpu,
        controllers: vec![ParticleController::Physics],
        physics: Some(ParticlePhysics {
            gravity: ParticleProperty::fixed(1.0),
            air_friction: ParticleProperty::fixed(0.0),
            rotational_friction: ParticleProperty::fixed(0.0),
        }),
        ..test_emitter(EmissionShape::Sprayer)
    };
    let landing = |world: FieldWorld| -> [f32; 3] {
        let mut particles = vec![Particle { inverse_lifespan: 0.01, ..test_particle() }];
        let mut ended = Vec::new();
        let mut last = transform_point(&transform, [0.0; 3]);
        while last[2] > 0.0 {
            emitter.step_in(
                ParticleState::default(),
                &mut particles,
                (1.0 / 60.0, world),
                [0.0; 3],
                ParticleDeaths { ended: &mut ended, dies_at_rest: false },
                None,
            );
            last = transform_point(&transform, particles[0].position);
        }
        last
    };
    let off = |at: [f32; 3]| ((at[0] - splash[0]).powi(2) + (at[1] - splash[1]).powi(2)).sqrt();
    let (fixed, old) = (landing(field_world_of(&transform)), landing(FieldWorld::default()));
    println!("lands {:.3} from the splash (old field {:.3}); inverse finite {}", off(fixed), off(old), affine_inverse(&transform)[0].is_finite());
    assert!(off(fixed) < 0.02, "straight below: {fixed:?}");
    assert!(off(old) > 0.3, "control: the old field slants: {old:?}");
}

/// Halo 3's mirrors come from the particle's seeds (`particle_render.hlsl`:
/// bit 0 of `256 * m_random`): a seed of 1/256 (one 256th up) mirrors, 2/256
/// does not, and 0.5 + 1/256 does. Control: each flip reads its own seed.
#[test]
fn halo3_mirrors_read_the_particles_seeds() {
    let mut seeds = [0.0; SEEDS];
    seeds[0] = 1.5 / 256.0;
    seeds[1] = 2.5 / 256.0;
    seeds[2] = 0.5 + 1.5 / 256.0;
    assert_eq!(sim::seed_flips(&seeds), [true, false, true]);
    seeds[0] = 2.5 / 256.0;
    assert_eq!(sim::seed_flips(&seeds), [false, false, true], "control: u alone changes");
}

/// A surface that answers every step with one hit, for the collider's tests.
#[derive(Debug)]
struct OneHit(SurfaceHit);

impl ParticleSurface for OneHit {
    fn first_hit(&self, _from: [f32; 3], _step: [f32; 3]) -> Option<SurfaceHit> {
        Some(self.0)
    }
}

/// FX-AUDIT: a hit on a level's surface reflects as `update_particles_collider`
/// (halo3.dll 0x180270AF8) does: the part along the surface kept by
/// `1 - friction`, the part into it turned back by `elasticity`, the particle
/// at the hit pushed out along the normal. Control: a floor gives what the
/// ground plane gives for the same step (`bounce`'s test), and a wall turns
/// the other axis.
#[test]
fn a_level_surface_reflects_as_the_collider_does() {
    let floor = SurfaceHit { point: [0.05, 0.0, 0.0], normal: [0.0, 0.0, 1.0], world_up: 1.0 };
    let (place, velocity) = reflect(floor, [1.0, 0.0, -2.0], 0.5, 0.25);
    let (plane_place, plane_velocity) = bounce([0.0, 0.0, 0.1], [1.0, 0.0, -2.0], ([0.0, 0.0, 1.0], 0.0), 0.1, 0.5, 0.25).unwrap();
    assert_eq!(velocity, plane_velocity, "a floor reflects as the ground does");
    assert!((0..3).all(|k| (place[k] - plane_place[k]).abs() < 1e-6), "{place:?} {plane_place:?}");
    let wall = SurfaceHit { point: [1.0, 0.0, 0.0], normal: [-1.0, 0.0, 0.0], world_up: 0.0 };
    let (place, velocity) = reflect(wall, [2.0, 0.0, -1.0], 0.5, 0.25);
    assert_eq!(velocity, [-1.0, 0.0, -0.75], "a wall turns x back and drags z");
    assert!((place[0] - (1.0 - PUSH_OUT)).abs() < 1e-6, "pushed out of the wall: {place:?}");
}

/// FX-AUDIT: on a level's surface a particle lands (the game's at-rest bit)
/// only where the normal's world `z` passes 0.8; it collides, and plays its
/// collision once, either way. Control: the ground plane lands every hit.
#[test]
fn a_particle_lands_only_on_a_surface_it_can_stand_on() {
    let collider = ParticleCollider::fixed(0.5, 0.25);
    let state = ParticleState { lod: 1.0, ..Default::default() };
    let run = |contact: Contact<'_>| {
        let mut particles = vec![Particle { velocity: [1.0, 0.0, -2.0], position: [0.0, 0.0, 0.1], ..test_particle() }];
        let mut hits = Vec::new();
        collider.update(&mut particles, state, contact, false, &mut hits, 0.1);
        (particles[0].landed, particles[0].colliding, hits.len())
    };
    let wall = OneHit(SurfaceHit { point: [0.0; 3], normal: [-1.0, 0.0, 0.0], world_up: 0.0 });
    let slope = OneHit(SurfaceHit { point: [0.0; 3], normal: [0.0, 0.6, 0.8], world_up: 0.8 });
    let floor = OneHit(SurfaceHit { point: [0.0; 3], normal: [0.0, 0.0, 1.0], world_up: 1.0 });
    assert_eq!(run(Contact::Surface(&wall)), (false, true, 1), "a wall holds nothing up");
    assert_eq!(run(Contact::Surface(&slope)), (false, true, 1), "0.8 itself is too steep (the game's `>`)");
    assert_eq!(run(Contact::Surface(&floor)), (true, true, 1));
    assert_eq!(run(Contact::Plane([0.0, 0.0, 1.0], 0.0)), (true, true, 1), "control: the ground");
}
