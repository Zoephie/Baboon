//! Tests of `crate::app::model_preview::gen3::shaders::animation` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use crate::app::model_preview::gen3::shaders::FunctionValues;
#[allow(unused_imports)]
use blam_tags::tag_function::FunctionType;

use crate::app::model_preview::gen3::shaders::*;

fn animation(input: &str, range: &str) -> Gen3Animation {
    Gen3Animation {
        uniform: String::new(),
        writes: Gen3Animated::First,
        function: blam_tags::TagFunction::parse(&[0; 32]).unwrap(),
        input: input.to_owned(),
        range: range.to_owned(),
        period: 1.0,
        clock: Gen3Clock::IndexShift,
    }
}

#[test]
fn an_empty_name_beside_a_named_one_reads_full() {
    let values = FunctionValues::from([("power".to_owned(), 0.25), ("heat".to_owned(), 0.5)]);
    let values = Some(&values);
    assert_eq!(animation("power", "").sample(0.0, 0, values), (0.25, 1.0));
    assert_eq!(animation("", "heat").sample(0.0, 0, values), (1.0, 0.5));
    assert_eq!(
        animation("power", "heat").sample(0.0, 0, values),
        (0.25, 0.5)
    );
    assert_eq!(animation("missing", "").sample(0.0, 0, values), (0.0, 1.0));
}

#[test]
fn render_time_is_the_clock_only_in_odst_screen_shaders() {
    let values = FunctionValues::new();
    let mut timed = animation("render_time", "");
    assert_eq!(
        timed.sample(0.25, 0, Some(&values)),
        (0.0, 1.0),
        "an object function, and none is set"
    );
    timed.clock = Gen3Clock::ScaledIndexShift;
    assert_eq!(timed.sample(0.25, 0, Some(&values)), (0.0, 1.0));
    timed.clock = Gen3Clock::ScaledIndexScreen;
    assert_eq!(timed.sample(0.25, 0, Some(&values)), (0.25, 0.0));
}

#[test]
fn unique_id_runs_each_object_out_of_step() {
    let mut unique = animation("unique_id", "");
    unique.period = 4.0;
    assert_eq!(unique.sample(1.0, 0, None), (0.25, 0.0));
    assert_eq!(
        unique.sample(1.0, 2, None),
        (0.75, 0.0),
        "Halo 3: time plus the object's index"
    );
    unique.clock = Gen3Clock::ScaledIndexShift;
    assert_eq!(unique.sample(1.0, 2, None).0, (1.0 + 2.0 * 1.37317) / 4.0);
}

#[test]
fn reachs_unique_id_holds_still_unless_the_function_is_periodic() {
    let mut unique = animation("unique_id", "");
    unique.period = 4.0;
    unique.clock = Gen3Clock::PeriodicIndexShift;
    let held = (2.0f32 * 1.37317).rem_euclid(1.0);
    assert_eq!(unique.sample(1.0, 2, None), (held, 0.0));
    assert_eq!(unique.sample(3.0, 2, None), (held, 0.0), "no time in it");
    unique.clock = Gen3Clock::ScaledIndexShift;
    assert_ne!(
        unique.sample(1.0, 2, None),
        unique.sample(3.0, 2, None),
        "ODST's runs on"
    );
}

/// A Reach structure instance's draw reads its own index (masked to 12
/// bits by the caller), well past a byte: forge_halo's pine, instance
/// 1386, holds its tint at `frac(1386 × 1.37317)`.
#[test]
fn reachs_unique_id_reads_a_structure_instance_index() {
    let mut unique = animation("unique_id", "");
    unique.period = 4.0;
    unique.clock = Gen3Clock::PeriodicIndexShift;
    let held = (1386.0f32 * 1.37317).rem_euclid(1.0);
    assert_eq!(unique.sample(1.0, 1386, None), (held, 0.0));
    assert_ne!(unique.sample(1.0, 1386, None), unique.sample(1.0, 0, None), "instances differ");
}

/// Whatever `sample` runs on the clock moves, so the viewport keeps
/// repainting it; an object function's input waits on the object.
#[test]
fn a_parameter_moves_exactly_when_it_runs_on_the_clock() {
    assert!(animation("", "").moves(), "nothing named");
    assert!(!animation("power", "").moves(), "an object function");
    let mut unique = animation("unique_id", "");
    for (clock, moves) in [
        (Gen3Clock::IndexShift, true),
        (Gen3Clock::ScaledIndexShift, true),
        (Gen3Clock::ScaledIndexScreen, true),
        (Gen3Clock::PeriodicIndexShift, false),
    ] {
        unique.clock = clock;
        assert_eq!(unique.moves(), moves, "unique_id on {clock:?}");
    }
    let mut timed = animation("time", "");
    for (clock, moves) in [
        (Gen3Clock::IndexShift, false),
        (Gen3Clock::ScaledIndexShift, false),
        (Gen3Clock::ScaledIndexScreen, true),
        (Gen3Clock::PeriodicIndexShift, false),
    ] {
        timed.clock = clock;
        assert_eq!(timed.moves(), moves, "time on {clock:?}");
    }
}

#[test]
fn nothing_named_runs_on_time() {
    assert_eq!(animation("", "").sample(0.25, 0, None), (0.25, 0.0));
}
