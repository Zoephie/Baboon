//! Tests of `crate::app::model_preview::animation::blend_screens` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_tags::animation::{Animation, AnimationGroup};
#[allow(unused_imports)]
use blam_tags::math::{RealPoint3d, RealQuaternion};
#[allow(unused_imports)]
use blam_tags::{NodeTransform, OverlayDelta, Pose, Skeleton, TagFile, TagStruct};
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::math::real_math::cross;
#[allow(unused_imports)]
use blam_sim::math::real_math::dot;
#[allow(unused_imports)]
use blam_sim::math::real_math::minus;
#[allow(unused_imports)]
use blam_sim::math::function_definitions::tag_function_at;

#[allow(unused_imports)]
use blam_sim::animations::blend_screens_reach::*;
use crate::app::model_preview::harness::kit::kit_root;
use crate::core::game::GameId;

/// `combat:rifle:aim_still_up`'s layout: yaw 0, −55° and +73.5° by pitch
/// ±90, ±45 and 0, and the spec's sixteen triangles.
fn aim_still_up() -> BlendScreenData {
    let degrees = |value: f32| value.to_radians();
    let mut points = Vec::new();
    for yaw in [0.0, -55.0, 73.5] {
        for pitch in [90.0, 45.0, 0.0, -45.0, -90.0] {
            points.push([degrees(yaw), degrees(pitch)]);
        }
    }
    let none = 0xFF;
    let triangles = [
        [0, 1, 11, 6, 12, 4],
        [2, 1, 7, 2, 9, 3],
        [1, 2, 12, 1, 5, 12],
        [3, 2, 7, 5, 1, 10],
        [11, 10, 0, none, none, 0],
        [3, 12, 2, 13, 2, 3],
        [1, 0, 6, 0, 8, 9],
        [4, 3, 9, 14, 11, none],
        [5, 6, 0, none, 6, none],
        [6, 7, 1, none, 1, 6],
        [7, 8, 3, none, 11, 3],
        [8, 9, 3, none, 7, 10],
        [12, 11, 1, none, 0, 2],
        [12, 3, 13, 5, 14, none],
        [4, 13, 3, 15, 13, 7],
        [4, 14, 13, none, none, 14],
    ];
    BlendScreenData {
        kind: 1,
        points,
        elements: triangles.to_vec(),
    }
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4)
}

#[test]
fn a_screen_whose_pitches_are_all_nan_clamps_yaw_without_panicking() {
    let screen = BlendScreenData {
        kind: 1,
        points: vec![[-1.0, f32::NAN], [1.0, f32::NAN]],
        elements: Vec::new(),
    };
    assert_eq!(screen.clamped(3.0, 0.25), (1.0, 0.25));
}

#[test]
fn dead_ahead_is_the_middle_frame_whole() {
    let (weights, frames, breaks) = aim_still_up().weights(0.0, 0.0).unwrap();
    assert_eq!(
        (weights, frames, breaks),
        ([1.0, 0.0, 0.0], [2, 1, 7], None)
    );
}

#[test]
fn the_spec_vectors_come_back() {
    let screen = aim_still_up();
    let at = |yaw: f32, pitch: f32| {
        screen
            .weights(yaw.to_radians(), pitch.to_radians())
            .unwrap()
    };
    let (weights, frames, _) = at(30.0, 20.0);
    assert!(
        close(weights, [0.75096, 0.24904, 0.40816]) && frames == [1, 2, 12],
        "{weights:?} {frames:?}"
    );
    let (weights, frames, _) = at(-30.0, -20.0);
    assert!(
        close(weights, [0.97778, 0.02222, 0.54545]) && frames == [3, 2, 7],
        "{weights:?} {frames:?}"
    );
    let (weights, frames, _) = at(100.0, 0.0);
    assert!(
        close(weights, [0.0, 0.0, 1.0]) && frames == [1, 2, 12],
        "clamped to 73.5: {weights:?} {frames:?}"
    );
    let (weights, frames, _) = at(60.0, 80.0);
    assert!(
        close(weights, [0.27222, 0.72778, 0.18367]) && frames == [11, 10, 0],
        "{weights:?} {frames:?}"
    );
}

#[test]
fn a_line_of_poses_splits_between_its_neighbours() {
    let degrees = |pitch: f32| [0.0, pitch.to_radians()];
    let points = [52.4, 33.1, 0.0, -30.2, -43.8].map(degrees).to_vec();
    let segments = [
        [4, 3, 0, 0xFF, 1, 0],
        [3, 2, 0, 0, 2, 0],
        [2, 1, 0, 1, 3, 0],
        [1, 0, 0, 2, 0xFF, 0],
    ];
    let line = BlendScreenData {
        kind: 0,
        points,
        elements: segments.to_vec(),
    };
    let (weights, frames, _) = line.weights(0.0, 0.0).unwrap();
    assert!(
        close(weights, [0.0, 1.0, 0.0]) && frames[..2] == [3, 2],
        "{weights:?} {frames:?}"
    );
    // The spec gives these pitches to a tenth of a degree, so the
    // weights here agree with its exact ones to a few thousandths.
    let (weights, frames, _) = line.weights(0.0, 20f32.to_radians()).unwrap();
    assert!(
        (weights[0] - 0.39518).abs() < 2e-3 && frames[..2] == [2, 1],
        "{weights:?} {frames:?}"
    );
}

#[test]
fn a_sphere_blends_pitch_on_its_own() {
    let degrees = |yaw: f32, pitch: f32| [yaw.to_radians(), pitch.to_radians()];
    let points = vec![
        degrees(-2.0, 0.0),
        degrees(180.0, 0.0),
        degrees(90.0, 0.0),
        degrees(-90.0, 0.0),
        degrees(0.0, -90.0),
        degrees(0.0, 90.0),
    ];
    // `banshee_d:acc`'s first triangle holds dead ahead, with its pitch-only
    // vertex 5; the rest of its triangles are not needed to reach it.
    let triangles = vec![
        [0, 2, 5, 0xFF, 0xFF, 0xFF],
        [3, 0, 4, 0xFF, 0xFF, 0xFF],
        [0, 3, 5, 0xFF, 0xFF, 0xFF],
        [2, 0, 4, 0xFF, 0xFF, 0xFF],
    ];
    let sphere = BlendScreenData {
        kind: 2,
        points,
        elements: triangles,
    };
    let (weights, frames, breaks) = sphere.weights(0.0, 30f32.to_radians()).unwrap();
    assert_eq!(breaks, Some(2));
    assert_eq!(frames[2], 5, "the pitch-only vertex last");
    assert!(
        (weights[2] - 1.0 / 3.0).abs() < 1e-4,
        "30 of its 90: {weights:?}"
    );
}

#[test]
fn a_partial_overlay_turns_part_of_the_way() {
    let mut transform = NodeTransform::IDENTITY;
    let half_turn = RealQuaternion {
        i: 0.0,
        j: 0.0,
        k: 1.0,
        w: 0.0,
    };
    let delta = OverlayDelta {
        rotation: Some(half_turn),
        translation: Some(RealPoint3d {
            x: 2.0,
            y: 0.0,
            z: 0.0,
        }),
        scale: Some(3.0),
    };
    lay(&mut transform, &delta, 0.5, false);
    assert!((transform.translation.x - 1.0).abs() < 1e-6);
    assert!((transform.scale - 2.0).abs() < 1e-6);
    assert!(
        (transform.rotation.k - 0.5).abs() < 1e-6 && (transform.rotation.w - 0.5).abs() < 1e-6,
        "unnormalized"
    );
    let mut whole = NodeTransform::IDENTITY;
    lay(&mut whole, &delta, 1.0, true);
    assert_eq!(whole.rotation, half_turn);
}

/// With `BLAM_TEST_HREK`: the Spartan's rifle idle names overlay group 57,
/// whose aim and look screens run at rest and its weapon-down and pain
/// screens do not; the aim screen leaves out the `look` mask's nodes.
#[test]
fn the_spartans_rifle_idle_runs_its_aim_and_look_screens() {
    let Some(root) = kit_root(GameId::HaloReach) else {
        return;
    };
    let path = std::path::Path::new(&root)
        .join("objects/characters/spartans/spartans.model_animation_graph");
    let graph = TagFile::read(path).unwrap();
    let animation = Animation::new(&graph).unwrap();
    let idle = animation.find("combat:rifle:idle").unwrap().index;
    assert_eq!(overlay_group(&graph, idle), Some(57));
    let skeleton = Skeleton::from_tag(&graph);
    let running = screens(&graph, idle, skeleton.nodes.len());
    let names: Vec<_> = running
        .iter()
        .filter_map(|screen| animation.get(screen.animation)?.name.clone())
        .collect();
    assert_eq!(
        names,
        ["combat:rifle:aim_still_up", "combat:rifle:look_still_up"]
    );
    let left_out: Vec<_> = (0..skeleton.nodes.len())
        .filter(|node| !running[0].mask[*node])
        .collect();
    assert_eq!(left_out, [27, 30, 38, 42]);
    assert!(
        running[1].mask.iter().all(|node| *node),
        "no mask is every node"
    );
}
