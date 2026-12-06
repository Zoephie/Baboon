use crate::app::model_preview::functions;
use super::*;

#[test]
fn a_shadow_fades_as_the_probe_grows_even() {
    assert_eq!(gen3_shadow_alpha(2.0), 0.0);
    assert_eq!(gen3_shadow_alpha(1.0), 0.0);
    assert_eq!(gen3_shadow_alpha(5.0), 0.5);
    assert_eq!(gen3_shadow_alpha(10.0), 1.0);
    let mut even = DEFAULT_PROBE;
    even.iter_mut().for_each(|channel| channel[1..].fill(0.0));
    let contrast = |probe: &[[f32; 9]; 3]| dominant_light(probe).2;
    assert!(
        contrast(&DEFAULT_PROBE) > contrast(&even),
        "{}",
        contrast(&even)
    );
}

#[test]
fn a_shield_shows_once_either_reading_rises() {
    let values =
        |name: &str, value: f32| functions::FunctionValues::from([(name.to_owned(), value)]);
    assert!(gen3_shield_showing(Some(&values(SHIELD_DAMAGE, 0.5)), None));
    assert!(gen3_shield_showing(Some(&values(OVERSHIELD, 0.5)), None));
    assert!(!gen3_shield_showing(Some(&values(OVERSHIELD, 0.0)), None));
    assert!(!gen3_shield_showing(Some(&values("body_vitality", 1.0)), None));
    assert!(!gen3_shield_showing(None, None));
}

#[test]
fn the_shield_reads_as_the_bytes_the_game_keeps() {
    let values = |pairs: &[(&str, f32)]| {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), *value))
            .collect::<functions::FunctionValues>()
    };
    // An overshield of 2.5 is half of the most, byte 127, read back times 5/255.
    let quantities = gen3_shield_quantities(3.0, Some(&values(&[(OVERSHIELD, 2.5)])), None);
    assert_eq!(quantities[0], 3.0);
    assert_eq!(quantities[2], 127.0 * 5.0 / 255.0);
    // Damage past whole holds at the full byte.
    let quantities = gen3_shield_quantities(0.0, Some(&values(&[(SHIELD_DAMAGE, 1.5)])), None);
    assert_eq!(quantities[1], 1.0);
    // Too little to reach a byte does not show.
    assert!(!gen3_shield_showing(Some(&values(&[(OVERSHIELD, 0.01)])), None));
    assert!(!gen3_shield_showing(Some(&values(&[(SHIELD_DAMAGE, 0.001)])), None));
}

/// WP16-a-S3-03: Halo 3 keeps shield readings for units alone (biped,
/// vehicle, giant; not a creature or a weapon), shows damage only on an
/// object whose own model has a shield impact effect, and an overshield on
/// any unit.
#[test]
fn a_halo_3_shield_shows_by_its_own_objects_type_and_model() {
    use crate::app::model_preview::gen3::shaders::Gen3ObjectShield;
    let values =
        |name: &str, value: f32| functions::FunctionValues::from([(name.to_owned(), value)]);
    let damaged = values(SHIELD_DAMAGE, 0.5);
    let over = values(OVERSHIELD, 2.5);
    let object = |group: &[u8; 4], impact_effect: bool| Gen3ObjectShield {
        impact_effect,
        ..Gen3ObjectShield::read(1, *group, None, None, None)
    };
    let biped = object(b"bipd", true);
    assert!(gen3_shield_showing(Some(&damaged), Some(&biped)));
    assert!(gen3_shield_showing(Some(&over), Some(&biped)));
    let plain = object(b"vehi", false);
    assert!(!gen3_shield_showing(Some(&damaged), Some(&plain)), "no impact effect");
    assert!(gen3_shield_showing(Some(&over), Some(&plain)), "an overshield needs none");
    assert!(object(b"gint", false).unit);
    for group in [b"weap", b"crea", b"scen"] {
        let other = object(group, true);
        assert!(!other.unit);
        assert!(!gen3_shield_showing(Some(&over), Some(&other)));
        assert_eq!(gen3_shield_quantities(1.0, Some(&over), Some(&other)), [1.0, 0.0, 0.0, 0.0]);
    }
    assert!(!object_shield_of(std::slice::from_ref(&biped), 2).unit, "an object with no record");
    assert!(object_shield_of(&[biped], 1).unit);
}

#[test]
fn only_modes_that_add_light_leave_coverage_alone() {
    assert!(gen3_adds_light(Gen3Blend::Additive));
    assert!(gen3_adds_light(Gen3Blend::AddSrcTimesSrcAlpha));
    assert!(!gen3_adds_light(Gen3Blend::AlphaBlend));
    assert!(!gen3_adds_light(Gen3Blend::Opaque));
}

#[test]
fn the_dominant_light_points_at_the_bright_side_and_turns_with_it() {
    let (fixed, intensity, _) = dominant_light(&DEFAULT_PROBE);
    assert!(fixed[1] > 0.9 && fixed[0] < 0.0, "{fixed:?}");
    assert!(
        intensity[..3].iter().all(|value| *value > 0.0),
        "{intensity:?}"
    );
    let (turned, again, _) = dominant_light(&turned_probe(std::f32::consts::FRAC_PI_2));
    assert!(
        (turned[0] + fixed[1]).abs() < 1e-4 && (turned[1] - fixed[0]).abs() < 1e-4,
        "{turned:?}"
    );
    assert!((again[0] - intensity[0]).abs() < 1e-3);
}

#[test]
fn frames_have_their_own_upload_names() {
    assert_ne!(frame_key("base", 0), frame_key("base", 1));
    assert_ne!(frame_key("base", 0), "base");
}

#[test]
fn no_turn_leaves_the_probe_alone() {
    for (turned, stored) in turned_probe(0.0)
        .iter()
        .flatten()
        .zip(DEFAULT_PROBE.iter().flatten())
    {
        assert!((turned - stored).abs() < 1e-5);
    }
}

#[test]
fn a_turn_moves_the_bright_side_and_keeps_the_sky_and_the_energy() {
    let turned = turned_probe(std::f32::consts::FRAC_PI_2);
    let [x, y] = [turned[0][3], turned[0][1]];
    let [stored_x, stored_y] = [DEFAULT_PROBE[0][3], DEFAULT_PROBE[0][1]];
    assert!(
        (x + stored_y).abs() < 1e-5 && (y - stored_x).abs() < 1e-5,
        "{x} {y}"
    );
    assert_eq!(turned[0][0], DEFAULT_PROBE[0][0]);
    assert_eq!(turned[0][2], DEFAULT_PROBE[0][2]);
    let energy = |channel: &[f32; 9]| channel[4..].iter().map(|value| value * value).sum::<f32>();
    assert!((energy(&turned[0]) - energy(&DEFAULT_PROBE[0])).abs() < 1e-4);
    assert!((turned[0][4] - DEFAULT_PROBE[0][4]).abs() > 0.01);
}

/// The row comes from the uniform's name in the kit's shader, so one past
/// the ten lighting constants is left unset rather than panicking.
#[test]
fn a_lighting_constant_past_the_tenth_row_is_unset() {
    use crate::app::model_preview::{
        state::ModelPreviewState, data::{RenderModelPreview, model_preview_data},
        frame::build_frame,
    };
    let preview = RenderModelPreview {
        game: Some(crate::core::game::GameId::Halo3),
        ..Default::default()
    };
    let data = model_preview_data(String::new(), String::new(), preview, Vec::new());
    let rect = eframe::egui::Rect::from_min_size(
        eframe::egui::Pos2::ZERO,
        eframe::egui::vec2(64.0, 64.0),
    );
    let frame = build_frame(&data, &ModelPreviewState::default(), rect, 0.0, [0.0; 3], &[]);
    assert!(frame_value(&frame, "p_lighting_constant_9", [64, 64]).is_some());
    assert!(frame_value(&frame, "p_lighting_constant_10", [64, 64]).is_none());
}

/// A screen shader's `alpha` overlay used to be rebuilt inside the uniform loop: every
/// name the pass carried paid a whole-map clone and a re-keyed `"alpha"` — twelve frames
/// of a nine-uniform pass copied the object's function values 108 times (the audit's
/// WP16a-03). The hoist: one build per pass; the map it returns is exactly the one the
/// loop used to make, its `alpha` reaches the animations, and the copy is gated on there
/// being an animation to read it.
#[test]
fn a_screen_shader_overlays_its_alpha_once_a_pass() {
    use crate::app::model_preview::{
        frame::{build_frame, ModelGpuFrame},
        functions::{copied_function_values, function_value_copies, FunctionValues},
        data::{model_preview_data, RenderModelPreview}, state::ModelPreviewState,
    };
    use crate::app::model_preview::gen3::shaders::Gen3Clock;

    let preview = RenderModelPreview {
        game: Some(crate::core::game::GameId::Halo3),
        ..Default::default()
    };
    let data = model_preview_data(String::new(), String::new(), preview, Vec::new());
    let rect = eframe::egui::Rect::from_min_size(
        eframe::egui::Pos2::ZERO,
        eframe::egui::vec2(64.0, 64.0),
    );
    let frame = ModelGpuFrame {
        function_values: Some(FunctionValues::from([
            ("alpha".to_owned(), 1.0),
            ("speed".to_owned(), 0.25),
        ])),
        ..build_frame(
            &data,
            &ModelPreviewState::default(),
            rect,
            0.0,
            [0.0; 3],
            &[],
        )
    };
    assert_eq!(
        frame.function_values_of(0).map(|values| values.len()),
        Some(2),
        "the frame answers no map, so the counts below would measure the clone of a `None`"
    );

    // `alpha` runs an animation, on a function that reads it: Identity over [0, 1]
    // evaluates to its input, so what the parameter ends up holding is the `alpha`
    // the animation saw.
    let mut identity = blam_tags::tag_function::H2Function::new(blam_tags::tag_function::FunctionType::Identity);
    identity.set_clamp_range(0.0, 1.0).unwrap();
    let function = blam_tags::TagFunction::parse_encoded(
        blam_tags::tag_function::FunctionEncoding::H2,
        &identity.to_bytes(),
    )
    .unwrap();
    let animated = vec![Gen3Animation {
        uniform: String::new(),
        writes: Gen3Animated::First,
        function,
        input: "alpha".to_owned(),
        range: String::new(),
        period: 1.0,
        clock: Gen3Clock::IndexShift,
    }];
    let read = |values: Option<&FunctionValues>| {
        let mut slot = [0.0; 4];
        animated[0].apply(&mut slot, 0.0, 0, values);
        slot
    };
    assert_ne!(
        read(Some(&FunctionValues::from([("alpha".to_owned(), 0.5)]))),
        read(Some(&FunctionValues::from([("alpha".to_owned(), 1.0)]))),
        "the fixture function does not read its input, so nothing below can show the alpha reaching an animation"
    );

    // The map itself: the frame's answers with the screen shader's `alpha` overlaid on
    // the frame's own value for that name, and nothing else changed.
    let overlay = screen_overlay(&frame, 0, &animated, Some(0.5))
        .expect("an animating material under a screen shader");
    assert_eq!(overlay.get("alpha"), Some(&0.5), "the screen shader's alpha is not what an animation on `alpha` reads");
    assert_eq!(overlay.get("speed"), Some(&0.25), "the frame's other answers did not survive the copy");
    let mut old = copied_function_values(frame.function_values_of(0)).unwrap_or_default();
    old.insert("alpha".to_owned(), 0.5);
    assert_eq!(overlay, old, "the hoisted overlay is not the map the loop used to build");
    assert_eq!(read(Some(&overlay))[0], 0.5, "the overlaid alpha never reaches the animation");
    assert_eq!(read(frame.function_values_of(0))[0], 1.0, "and without the overlay the frame's own alpha is what reads");

    // Twelve frames of one pass, hoisted, against the same twelve frames run the way
    // the loop used to: one map per pass, where a nine-uniform pass used to pay nine.
    let before = function_value_copies();
    for _ in 0..12 {
        let overlay = screen_overlay(&frame, 0, &animated, Some(0.5));
        let _values = overlay.as_ref().or_else(|| frame.function_values_of(0));
    }
    let per_pass = function_value_copies() - before;
    let before = function_value_copies();
    for _ in 0..12 {
        for _ in 0..9 {
            let _values = screen_overlay(&frame, 0, &animated, Some(0.5));
        }
    }
    let per_uniform = function_value_copies() - before;
    assert_eq!(
        (per_pass, per_uniform),
        (12, 108),
        "twelve frames of a nine-uniform screen pass copied the object's values {per_uniform} times; once a pass is twelve"
    );

    // The gate: the copy is the overlay's, and the overlay is the animations'.
    let before = function_value_copies();
    assert!(
        screen_overlay(&frame, 0, &[], Some(0.5)).is_none(),
        "a material animating nothing overlaid an alpha nobody reads"
    );
    assert!(screen_overlay(&frame, 0, &animated, None).is_none(), "no screen shader draws, so there is no alpha to overlay");
    assert_eq!(function_value_copies(), before, "a skipped overlay still copied the map");
}

/// WP16a-22: a frame whose targets cannot be made tried again the next frame,
/// allocating and freeing them sixty times a second. A failure is remembered
/// for what it was made for; a new size (or depth renderbuffer) tries again,
/// and a success forgets the failure.
#[test]
fn a_failed_make_is_not_retried_until_its_key_changes() {
    use crate::app::model_preview::gl::target::FailedAt;
    let mut failed = FailedAt::default();
    let mut tries = 0;
    let mut attempt = |failed: &mut FailedAt<[i32; 2]>, size, works: bool| {
        failed.make(size, || {
            tries += 1;
            works.then_some(())
        })
    };
    assert_eq!(attempt(&mut failed, [64, 64], false), None);
    assert_eq!(attempt(&mut failed, [64, 64], true), None, "retried at the size that failed");
    assert_eq!(attempt(&mut failed, [128, 64], true), Some(()), "a new size is not tried");
    assert_eq!(attempt(&mut failed, [64, 64], true), Some(()), "the success did not forget the failure");
    drop(attempt);
    assert_eq!(tries, 3);
}

/// WP16-a-S4-03: `bound_sphere` was the merged preview's bounds for every
/// object. Each object takes its own definition's sphere, posed by the node
/// that carries it, and the opened object's grows to hold what is attached
/// under it, as `object_compute_bounding_sphere_recursive` grows an ultimate
/// parent's.
#[test]
fn each_object_bounds_its_shield_with_its_own_sphere() {
    use crate::app::model_preview::gen3::shaders::Gen3BoundSphere;
    let object = |object: u8, center: [f32; 3], node: usize, radius: f32| Gen3ObjectShield {
        bound: Some(Gen3BoundSphere { center, node, radius }),
        ..Gen3ObjectShield::read(object, *b"bipd", None, None, None)
    };
    let shields = [object(0, [0.0, 0.0, 1.0], 0, 1.0), object(1, [3.0, 0.0, 1.0], 2, 0.5)];
    assert_eq!(gen3_bound_sphere(&shields, 1, None), Some([3.0, 0.0, 1.0, 0.5]), "an attached object's own");
    assert_eq!(gen3_bound_sphere(&shields, 0, None), Some([0.0, 0.0, 1.0, 3.5]), "the opened one holds the attached one");
    assert_eq!(gen3_bound_sphere(&shields, 2, None), None, "an object the load kept no sphere for");
    // Node 2 moved 4 along y: the attached sphere follows, and the opened
    // one grows to reach it.
    let rest = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let moved = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 4.0], [0.0, 0.0, 1.0, 0.0]];
    let bones: Vec<[f32; 4]> = [rest, rest, moved].into_iter().flatten().collect();
    assert_eq!(gen3_bound_sphere(&shields, 1, Some(&bones)), Some([3.0, 4.0, 1.0, 0.5]));
    assert_eq!(gen3_bound_sphere(&shields, 0, Some(&bones)), Some([0.0, 0.0, 1.0, 5.5]));
}

/// WP16-a-S7-01: the camo pass lays its colour over what it hides, or draws
/// opaque in its place, and never zeroes what is already drawn: the old
/// `blend_func(ZERO, ZERO)` pass under the bloom erased the particles and
/// blended parts already composited in front of the object.
#[test]
fn camo_draws_over_what_it_hides_and_zeroes_nothing() {
    use eframe::glow;
    use crate::app::model_preview::gl::pass_state::StateCall::*;
    let array = glow::NativeVertexArray(std::num::NonZeroU32::new(5).unwrap());
    let zeroes = |calls: &[_]| calls.contains(&BlendFunc(glow::ZERO, glow::ZERO));
    let blended = super::blend::camo_state(false, false, array);
    let calls = blended.calls();
    assert!(!zeroes(calls));
    assert!(calls.contains(&BlendFunc(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA)));
    assert!(calls.contains(&Enable(glow::BLEND)) && !calls.contains(&Disable(glow::BLEND)));
    assert_eq!(calls.iter().rev().find(|call| matches!(call, DepthMask(_))), Some(&DepthMask(false)));
    assert!(calls.contains(&Enable(glow::DEPTH_TEST)) && calls.contains(&DepthFunc(glow::LEQUAL)));
    let opaque = super::blend::camo_state(true, false, array);
    let calls = opaque.calls();
    assert!(!zeroes(calls));
    // Fully transparent camo draws opaque, writing depth, after the blended setup.
    assert_eq!(&calls[calls.len() - 2..], &[Disable(glow::BLEND), DepthMask(true)]);
    assert_eq!(super::blend::after_camo_state().calls(), &[Enable(glow::BLEND), DepthMask(false)]);
}

/// WP16-a-S7-01: camo is one element of the blended sort at the object's
/// origin (`submit_object_hierarchy_for_special_traits_recursive` adds it at
/// `parent_origin`, `_transparent_sort_layer_normal`): a normal-layer part
/// farther than the origin draws before it, a nearer one after, and a
/// pre-pass part before it however near.
#[test]
fn camo_sorts_at_the_objects_origin_among_the_blended_parts() {
    use super::stages::{Transparent, camo_sort_distance, far_to_near};
    use super::layered_distance;
    use crate::app::model_preview::common::view::ViewFrame;
    // Five units back from the origin, looking along +y at it.
    let view = ViewFrame {
        eye: [0.0, -5.0, 0.0],
        forward: [0.0, 1.0, 0.0],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
    };
    assert_eq!(camo_sort_distance(&view), layered_distance(crate::app::model_preview::common::sprites::GlobalSortLayer::Normal, 5.0));
    let mut items = vec![
        (layered_distance(crate::app::model_preview::common::sprites::GlobalSortLayer::Normal, 2.0), Transparent::Part("near")),
        (layered_distance(crate::app::model_preview::common::sprites::GlobalSortLayer::PrePass, 1.0), Transparent::Part("pre-pass")),
        (layered_distance(crate::app::model_preview::common::sprites::GlobalSortLayer::Normal, 8.0), Transparent::Part("far")),
        (camo_sort_distance(&view), Transparent::Camo),
    ];
    far_to_near(&mut items);
    let order: Vec<_> = items
        .iter()
        .map(|(_, item)| match item {
            Transparent::Part(name) => *name,
            Transparent::Camo => "camo",
        })
        .collect();
    assert_eq!(order, ["pre-pass", "far", "camo", "near"]);
}
