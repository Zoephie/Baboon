//! Tests of `crate::app::model_preview::animation::ik::weapon` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_tags::math::Matrix4;
#[allow(unused_imports)]
use blam_sim::objects::object_markers::MarkerFrame;
#[allow(unused_imports)]
use blam_sim::objects::object_markers::attach_point;
#[allow(unused_imports)]
use blam_sim::objects::object_markers::attach_vector;
#[allow(unused_imports)]
use blam_sim::math::real_math::axis_of;
#[allow(unused_imports)]
use blam_sim::math::real_math::cross;
#[allow(unused_imports)]
use blam_sim::math::real_math::dot;
#[allow(unused_imports)]
use blam_sim::math::real_math::matrix_of;
#[allow(unused_imports)]
use blam_sim::math::real_math::minus;
#[allow(unused_imports)]
use blam_sim::math::real_math::place_of;
#[allow(unused_imports)]
use blam_sim::math::real_math::plus;
#[allow(unused_imports)]
use blam_sim::math::real_math::rigid_inverse;
#[allow(unused_imports)]
use blam_sim::math::real_math::scaled;
#[allow(unused_imports)]
use blam_sim::math::real_math::unit_by_reciprocal;
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::RenderModelPreviewNode;

#[allow(unused_imports)]
use blam_sim::animations::animation_ik::weapon::*;
use blam_sim::math::real_math::IDENTITY;

fn at(x: f32, y: f32, z: f32) -> Matrix4 {
    matrix_of(MarkerFrame::ORIGIN.axes, [x, y, z])
}

fn distance(a: &Matrix4, b: &Matrix4) -> f32 {
    let gap = minus(place_of(a), place_of(b));
    dot(gap, gap).sqrt()
}

#[test]
fn an_arm_reaches_keeping_its_length_and_its_side() {
    let (mut shoulder, mut elbow, mut hand) =
        (at(0.0, 0.0, 0.0), at(1.0, 0.0, 0.0), at(1.0, 1.0, 0.0));
    reach_with_arm(at(1.2, 0.2, 0.0), &mut shoulder, &mut elbow, &mut hand);
    assert!(distance(&hand, &at(1.2, 0.2, 0.0)) < 1e-5);
    assert!((distance(&elbow, &shoulder) - 1.0).abs() < 1e-5);
    assert!((distance(&hand, &elbow) - 1.0).abs() < 1e-5);
    // The elbow started below the line to the goal, and stays there.
    assert!(place_of(&elbow)[1] < place_of(&elbow)[0]);
    // Each bone's first axis still runs down it.
    let down = unit_by_reciprocal(minus(place_of(&elbow), place_of(&shoulder)));
    assert!(dot(axis_of(&shoulder, 0), down) > 0.999);
}

#[test]
fn a_goal_out_of_reach_leaves_the_arm_just_short_of_straight() {
    let (mut shoulder, mut elbow, mut hand) =
        (at(0.0, 0.0, 0.0), at(1.0, 0.0, 0.0), at(1.0, 1.0, 0.0));
    reach_with_arm(at(5.0, 0.0, 0.0), &mut shoulder, &mut elbow, &mut hand);
    assert!((distance(&hand, &shoulder) - 2.0 * LONGEST_REACH).abs() < 1e-5);
}

/// Bad data gives an arm whose joints sit together: it stays as it was.
#[test]
fn an_arm_with_no_length_is_left_alone() {
    let (mut shoulder, mut elbow, mut hand) =
        (at(1.0, 0.0, 0.0), at(1.0, 0.0, 0.0), at(1.0, 0.0, 0.0));
    reach_with_arm(at(3.0, 0.0, 0.0), &mut shoulder, &mut elbow, &mut hand);
    let all = [shoulder, elbow, hand]
        .map(|matrix| matrix.m.into_iter().flatten().all(f32::is_finite));
    assert_eq!(all, [true; 3]);
    assert_eq!(distance(&hand, &at(1.0, 0.0, 0.0)), 0.0);
}

#[test]
fn ik_runs_through_idle_and_stops_for_actions() {
    assert!(clip_runs_weapon_ik("stand rifle idle"));
    assert!(clip_runs_weapon_ik("stand rifle move-front"));
    assert!(!clip_runs_weapon_ik("stand rifle ar melee"));
    assert!(!clip_runs_weapon_ik("stand rifle ar reload-1"));
    assert!(!clip_runs_weapon_ik("stand rifle throw-grenade"));
    assert!(!clip_runs_weapon_ik("stand rifle s-ping gut"));
    assert!(!clip_runs_weapon_ik("stand rifle h-kill l-hand%1"));
    assert!(clip_runs_weapon_ik("stand rifle move-front%0"));
    assert!(!clip_runs_weapon_ik("stand rifle evade-left"));
    // An overlay leaves the state alone, so it keeps the hand on.
    assert!(clip_runs_weapon_ik("stand rifle ar fire-1"));
    assert!(clip_runs_weapon_ik("stand rifle ar chamber-1"));
}

#[test]
fn ik_belongs_to_the_held_weapons_clips() {
    let ik = WeaponIk {
        scope: "rifle".to_owned(),
        hand: 2,
        elbow: 1,
        shoulder: 0,
        hand_from_marker: IDENTITY,
        weapon_node: 3,
        grip: IDENTITY,
        carried: Vec::new(),
    };
    assert!(ik.runs_through("stand rifle idle"));
    assert!(!ik.runs_through("stand unarmed idle"));
    assert!(!ik.runs_through("stand rifle ar melee"));
}
