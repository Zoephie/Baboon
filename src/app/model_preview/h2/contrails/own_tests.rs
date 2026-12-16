//! Tests of `crate::app::model_preview::h2::contrails` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use std::collections::VecDeque;
#[allow(unused_imports)]
use std::sync::Arc;
#[allow(unused_imports)]
use blam_tags::{TagFieldData, TagFile, TagStruct};
#[allow(unused_imports)]
use blam_sim::tag_files::tag_options_halo1::CeOption;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_options_halo1::FadeMode;
#[allow(unused_imports)]
use blam_sim::effects::contrails_common::ContrailScales;
#[allow(unused_imports)]
use blam_sim::effects::contrails_common::ContrailSequence;
#[allow(unused_imports)]
use blam_sim::effects::contrails_common::contrail_fade;
#[allow(unused_imports)]
use blam_sim::effects::contrails_common::contrail_frames;
#[allow(unused_imports)]
use blam_sim::effects::contrails_common::points_due;
#[allow(unused_imports)]
use blam_sim::effects::contrails_common::scaled_by;
#[allow(unused_imports)]
use blam_sim::effects::contrails_common::spread_point;
#[allow(unused_imports)]
use blam_sim::effects::contrails_common::trim_done_tail;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::Image;
#[allow(unused_imports)]
use blam_sim::render::render_view::ViewFrame;
#[allow(unused_imports)]
use blam_sim::render::render_view::posed_on;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::FunctionValues;
#[allow(unused_imports)]
use blam_tags::render_method::AlphaBlendMode;
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
#[allow(unused_imports)]
use blam_sim::game::game_clock::SimClock;
#[allow(unused_imports)]
use blam_sim::game::game_clock::frame_steps;
#[allow(unused_imports)]
use crate::app::model_preview::load::TagReader;
#[allow(unused_imports)]
use blam_sim::objects::attachment_markers_halo2::CONTRAIL_MARKERS;
#[allow(unused_imports)]
use blam_sim::objects::attachment_markers_halo2::h2_attachments_of;
#[allow(unused_imports)]
use blam_sim::objects::attachment_markers_halo2::h2_markers;
#[allow(unused_imports)]
use blam_sim::objects::lights_halo2::attachment_value;
#[allow(unused_imports)]
use blam_sim::objects::object_attachments::attached;
#[allow(unused_imports)]
use blam_sim::objects::object_markers::MarkerFrame;
#[allow(unused_imports)]
use blam_tags::math::real_math::checked_unit;
#[allow(unused_imports)]
use blam_tags::math::real_math::cross;
#[allow(unused_imports)]
use blam_tags::math::real_math::unit_or_up;
#[allow(unused_imports)]
use blam_tags::math::real_math::unit_unless_under_micro;
#[allow(unused_imports)]
use blam_sim::math::random_math::high16_over_65536;
#[allow(unused_imports)]
use blam_sim::math::random_math::lcg_step;

#[allow(unused_imports)]
use blam_sim::effects::contrails_halo2::*;
use blam_sim::game::game_clock::resume_point;

/// A contrail's scale is the frame's function value, read per contrail -- not per
/// contrail per step. A field that has just reset replays `PRE_ROLL` of its own history,
/// which is 240 steps, and each one used to ask the frame again.
#[test]
fn a_contrail_step_reads_the_frames_values_once_per_contrail() {
    use std::cell::Cell;

    let mut values = FunctionValues::new();
    values.insert("speed".to_owned(), 2.0);
    values.insert("thin".to_owned(), 0.25);
    let contrails = vec![
        contrail(0, "speed"),
        contrail(1, "thin"),
        contrail(0, ""),
        contrail(2, "speed"),
    ];
    let asks = Cell::new(0usize);
    let mut field = H2ContrailField::default();
    field.advance(
        &contrails,
        |object| {
            asks.set(asks.get() + 1);
            values_for(&values, object)
        },
        None,
        0.5,
        0,
    );
    let steps = frame_steps(0.5 - PRE_ROLL, 0.5).count();
    assert!(
        steps > 100,
        "a reset is supposed to replay its pre-roll; this one stepped {steps}"
    );
    // The third names no function, so it never asks: reading them is what `scale_by` is for.
    let named = contrails.iter().filter(|c| !c.scale_by.is_empty()).count();
    assert_eq!(
        asks.get(),
        named,
        "one frame asked the frame for its values {} times for {} contrails ({} of them \
         with a scale name), across {steps} steps -- the step loop still reads them per step",
        asks.get(),
        contrails.len(),
        named
    );

    // It is a read, not a skip: the value reached the points it spawns, and a different
    // value would have spawned differently.
    let scales: Vec<f32> = field
        .running
        .iter()
        .filter_map(|running| running.points.back())
        .map(|point| point.scale)
        .collect();
    assert!(
        !scales.is_empty(),
        "nothing spawned, so asking nothing would have passed too"
    );
    let mut quiet = H2ContrailField::default();
    quiet.advance(&contrails, |_| None, None, 0.5, 0);
    let without: Vec<f32> = quiet
        .running
        .iter()
        .filter_map(|running| running.points.back())
        .map(|point| point.scale)
        .collect();
    assert_ne!(
        scales, without,
        "the frame's values make no difference to what a contrail spawns at"
    );
    // The step asks once per contrail whether there are points to fill or not.
    let asks = Cell::new(0usize);
    let mut again = H2ContrailField::default();
    again.advance(
        &contrails,
        |object| {
            asks.set(asks.get() + 1);
            values_for(&values, object)
        },
        None,
        1.5,
        0,
    );
    assert_eq!(
        asks.get(),
        named,
        "a second frame asked {} times for {} contrails that name a function",
        asks.get(),
        named
    );

    fn values_for(values: &FunctionValues, object: u8) -> Option<&FunctionValues> {
        // Object 0 and 1 carry functions; 2 has none attached, as a real frame answers.
        (object <= 1).then_some(values)
    }
}

/// A contrail held at its point cap owes nothing for what the cap
/// refused, so once its function turns it off it lets go of nothing more.
#[test]
fn a_saturated_contrail_turned_off_spawns_no_backlog() {
    let mut fast = contrail(0, "on");
    let def = Arc::make_mut(&mut fast.def);
    def.rate = 10_000.0;
    def.states = vec![state(0.05, 0.0), state(0.0, 0.0)];
    let contrails = vec![fast];
    let on = FunctionValues::from([("on".to_owned(), 1.0)]);
    let off = FunctionValues::from([("on".to_owned(), 0.0)]);
    let mut field = H2ContrailField::default();
    field.advance(&contrails, |_| Some(&on), None, 0.5, 0);
    assert!(!field.running[0].points.is_empty(), "it was spawning");
    field.advance(&contrails, |_| Some(&off), None, 2.0, 0);
    assert!(
        field.running[0].points.is_empty(),
        "{} points let go after the contrail was turned off",
        field.running[0].points.len()
    );
}

/// A contrail lets go of its rate a second, newest first, over the
/// pre-roll a fresh field replays; time run back starts it over.
#[test]
fn a_contrail_spawns_at_its_rate_newest_first_and_starts_over_when_time_runs_back() {
    let mut slow = contrail(0, "");
    let def = Arc::make_mut(&mut slow.def);
    def.rate = 10.0;
    def.states = vec![state(100.0, 0.0), state(0.0, 0.0)];
    let contrails = vec![slow];
    let mut field = H2ContrailField::default();
    field.advance(&contrails, |_| None, None, 0.5, 0);
    // `contrail_new`'s point, then one at once and one every tenth of a
    // second after.
    let count = field.running[0].points.len();
    assert!((40..=43).contains(&count), "{count} points over the 4 s pre-roll");
    let points = &field.running[0].points;
    assert!(
        points.front().unwrap().age <= points.back().unwrap().age,
        "the newest point is first"
    );
    // A 9.5 s jump is a stall: it picks up at `resume_point`, one frame
    // gap past the pre-roll before 10 s, and spawns at the rate from there.
    field.advance(&contrails, |_| None, None, 10.0, 0);
    let resumed = resume_point(0.5, 10.0, PRE_ROLL);
    let owed = ((10.0 - resumed) * 10.0) as usize;
    let after = field.running[0].points.len();
    assert!(
        (count + owed - 2..=count + owed + 2).contains(&after),
        "{after} points after resuming at {resumed} s from {count}"
    );
    field.advance(&contrails, |_| None, None, 0.5, 0);
    let again = field.running[0].points.len();
    assert!((40..=43).contains(&again), "{again} points after time ran back");
}

/// Points let go of the tail as they finish their last state, oldest
/// first, so a short-lived contrail holds about a life's worth.
#[test]
fn finished_points_go_from_the_tail() {
    let mut brief = contrail(0, "");
    let def = Arc::make_mut(&mut brief.def);
    def.rate = 10.0;
    def.states = vec![state(0.5, 0.0), state(0.0, 0.0)];
    let contrails = vec![brief];
    let mut field = H2ContrailField::default();
    field.advance(&contrails, |_| None, None, 0.5, 0);
    let count = field.running[0].points.len();
    assert!(count < 10, "{count} points held; about half a second's should be");
    // `contrail_update_points` keeps one done point as the tail's anchor
    // until the point before it is done too (WP15-a-S7-01): only the
    // tail may be done.
    let points = &field.running[0].points;
    assert!(points.iter().take(count - 1).all(|point| !point.done));
}

/// A ribbon is a quad between each two points, none for a render type
/// the game does not draw, each corner coloured by its own point.
#[test]
fn a_ribbon_is_a_quad_between_each_two_points_its_ends_faded() {
    let view = ViewFrame {
        eye: [0.0, -10.0, 0.0],
        forward: [0.0, 1.0, 0.0],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
    };
    let mut drawn = contrail(0, "");
    let def = Arc::make_mut(&mut drawn.def);
    def.rate = 10.0;
    def.states = vec![state(100.0, 0.0), state(0.0, 0.0)];
    def.shape = Some(ContrailShape::ViewerFacing);
    let contrails = vec![drawn];
    let mut field = H2ContrailField::default();
    field.advance(&contrails, |_| None, None, 0.5, 0);
    let count = field.running[0].points.len();
    assert!(count > 2);
    let white = [[1.0; 3]; 4];
    let mut quads = Vec::new();
    field.quads(0, &contrails[0], &view, &white, &mut quads);
    assert_eq!(quads.len(), count - 1);
    // WP15-a-S5-01: the ends go clear at their own corners, the
    // neighbouring corners keep their point's alpha.
    assert_eq!(quads[0].colors[0][3], 0.0, "the head's corners");
    assert_eq!(quads[0].colors[2][3], 0.0);
    assert!(quads[0].colors[1][3] > 0.0, "the next point's corners keep theirs");
    let tail = quads.last().unwrap();
    assert_eq!(tail.colors[1][3], 0.0, "the tail's corners");
    assert_eq!(tail.colors[3][3], 0.0);
    assert!(tail.colors[0][3] > 0.0);
    assert!(quads[0].mean_color()[3] < quads[count / 2].mean_color()[3]);
    let unsupported = H2ContrailAt {
        def: Arc::new(H2ContrailDef {
            shape: None,
            ..(*contrails[0].def).clone()
        }),
        ..contrails[0].clone()
    };
    let mut none = vec![quads[0]];
    field.quads(0, &unsupported, &view, &white, &mut none);
    assert!(none.is_empty(), "and the list is cleared, not appended to");
    // WP15-a-S4-01: a contrail that takes change colour B is tinted by
    // it in red, green and blue, its alpha untouched; one that takes
    // none stays as its states colour it.
    let colors = [[1.0; 3], [0.5, 0.25, 0.0], [1.0; 3], [1.0; 3]];
    let tinted = H2ContrailAt {
        change_color: Some(1),
        ..contrails[0].clone()
    };
    let mut by_b = Vec::new();
    field.quads(0, &tinted, &view, &colors, &mut by_b);
    let middle = count / 2;
    let [red, green, blue, alpha] = quads[middle].colors[0];
    assert_eq!(by_b[middle].colors[0], [red * 0.5, green * 0.25, blue * 0.0, alpha]);
    let mut plain = Vec::new();
    field.quads(0, &contrails[0], &view, &colors, &mut plain);
    assert_eq!(plain, quads);
}

/// WP15-a-S5-01: a two-point contrail fades both ends -- the old rule
/// spared the head below three points -- and `first point unfaded` /
/// `last point unfaded` keep theirs.
#[test]
fn a_two_point_contrail_fades_both_ends_unless_flagged() {
    let view = ViewFrame {
        eye: [0.0, -10.0, 0.0],
        forward: [0.0, 1.0, 0.0],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
    };
    let mut at = contrail(0, "");
    Arc::make_mut(&mut at.def).shape = Some(ContrailShape::Vertical);
    let mut field = two_points([0.0; 3], [1.0, 0.0, 0.0]);
    let mut quads = Vec::new();
    field.quads(0, &at, &view, &[[1.0; 3]; 4], &mut quads);
    assert_eq!(quads.len(), 1);
    assert!(quads[0].colors.iter().all(|color| color[3] == 0.0));
    let def = Arc::make_mut(&mut at.def);
    def.first_point_unfaded = true;
    def.last_point_unfaded = true;
    field = two_points([0.0; 3], [1.0, 0.0, 0.0]);
    field.quads(0, &at, &view, &[[1.0; 3]; 4], &mut quads);
    assert!(quads[0].colors.iter().all(|color| color[3] > 0.0));
}

/// A field holding two points, the head at `head` and the
/// tail at `tail`, in state 0.
fn two_points(head: [f32; 3], tail: [f32; 3]) -> H2ContrailField {
    let point = |place| {
        let mut point = Point::new(place, [0.0; 3], 1.0);
        point.state = 0;
        point.moving_on = false;
        point.inverse = 1.0;
        point
    };
    H2ContrailField {
        running: vec![RunningContrail {
            points: VecDeque::from([point(head), point(tail)]),
            value: 1.0,
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// WP15-a-S8-01: across a horizontal ribbon is along turned a quarter
/// anticlockwise about z, across a viewer-facing one is the eye crossed
/// with along; the side across points to takes v at the offset.
#[test]
fn a_ribbon_lies_across_as_the_vertex_builder_lays_it() {
    // Newest first: along runs from the head at the origin to +x.
    let points = VecDeque::from([
        Point::new([0.0; 3], [0.0; 3], 1.0),
        Point::new([1.0, 0.0, 0.0], [0.0; 3], 1.0),
    ]);
    let eye = [0.0, -10.0, 0.0];
    let (across, normal) = ribbon_axes(ContrailShape::Horizontal, &points, 0, eye);
    assert_eq!(across, [0.0, 1.0, 0.0]);
    assert_eq!(normal, [0.0, 0.0, 1.0]);
    let (across, normal) = ribbon_axes(ContrailShape::Vertical, &points, 1, eye);
    assert_eq!(across, [0.0, 0.0, 1.0]);
    assert_eq!(normal, [0.0, 1.0, 0.0]);
    // to_eye = eye - head = (0, -10, 0); cross((0, -10, 0), (1, 0, 0))
    // = (0, 0, 10), CE's `render_contrail` sign.
    let (across, _) = ribbon_axes(ContrailShape::ViewerFacing, &points, 0, eye);
    assert_eq!(across, [0.0, 0.0, 1.0]);
    let mut at = contrail(0, "");
    Arc::make_mut(&mut at.def).shape = Some(ContrailShape::Horizontal);
    let field = two_points([0.0; 3], [1.0, 0.0, 0.0]);
    let mut quads = Vec::new();
    let view = ViewFrame {
        eye,
        forward: [0.0, 1.0, 0.0],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
    };
    field.quads(0, &at, &view, &[[1.0; 3]; 4], &mut quads);
    let [top, _, bottom, _] = quads[0].corners;
    assert!(top[1] > 0.0 && top[4] == 0.0, "+across takes v = 0: {top:?}");
    assert!(bottom[1] < 0.0 && bottom[4] == 1.0, "-across takes v = repeats: {bottom:?}");
}

/// WP15-a-S5-02: a contrail that fades when perpendicular is clear seen
/// edge on and whole seen face on; with no fade mode, whole either way.
#[test]
fn a_point_fades_by_how_its_ribbon_faces_the_eye() {
    let mut at = contrail(0, "");
    let def = Arc::make_mut(&mut at.def);
    def.shape = Some(ContrailShape::Horizontal);
    def.first_point_unfaded = true;
    def.last_point_unfaded = true;
    def.fade_mode = FadeMode::WhenPerpendicular;
    let field = two_points([0.0; 3], [1.0, 0.0, 0.0]);
    let looking = |eye: [f32; 3]| ViewFrame {
        eye,
        forward: [0.0, 1.0, 0.0],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
    };
    let mut quads = Vec::new();
    field.quads(0, &at, &looking([0.0, 0.0, 10.0]), &[[1.0; 3]; 4], &mut quads);
    let face_on = quads[0].colors[0][3];
    field.quads(0, &at, &looking([0.0, -10.0, 0.0]), &[[1.0; 3]; 4], &mut quads);
    let edge_on = quads[0].colors[0][3];
    assert!(face_on > 0.9 && edge_on < 0.01, "{face_on} {edge_on}");
    Arc::make_mut(&mut at.def).fade_mode = FadeMode::None;
    field.quads(0, &at, &looking([0.0, -10.0, 0.0]), &[[1.0; 3]; 4], &mut quads);
    assert_eq!(quads[0].colors[0][3], face_on);
}

/// WP15-a-S3-03: the texture scrolls u down and v up by the scaled
/// animation rates, and the repeats scale by the function value, where
/// the root scale flags say; a tag whose raw animation is nothing does
/// not scroll.
#[test]
fn a_contrail_scrolls_and_repeats_by_its_scale_flags() {
    let mut at = contrail(0, "half");
    let def = Arc::make_mut(&mut at.def);
    def.scroll = [2.0, 4.0];
    def.scales.scroll = [true, false];
    def.repeats = [3.0, 1.0];
    def.scales.repeats = [true, false];
    def.shape = Some(ContrailShape::Vertical);
    let half = FunctionValues::from([("half".to_owned(), 0.5)]);
    let mut field = H2ContrailField::default();
    field.advance(std::slice::from_ref(&at), |_| Some(&half), None, 0.0, 0);
    field.advance(std::slice::from_ref(&at), |_| Some(&half), None, 1.0, 0);
    let [u, v] = field.running[0].scroll;
    let seconds = 1.0 + PRE_ROLL;
    assert!((u + 1.0 * seconds).abs() < 0.05, "u -= 2 * 0.5 a second: {u}");
    assert!((v - 4.0 * seconds).abs() < 0.05, "v += 4 a second, unscaled: {v}");
    let view = ViewFrame {
        eye: [0.0, -10.0, 0.0],
        forward: [0.0, 1.0, 0.0],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
    };
    let mut quads = Vec::new();
    field.quads(0, &at, &view, &[[1.0; 3]; 4], &mut quads);
    let [top, next_top, ..] = quads[0].corners;
    assert!((top[3] - u).abs() < 1e-4 && (top[4] - v).abs() < 1e-4);
    assert!((top[3] - next_top[3] - 1.5).abs() < 1e-4, "repeats u 3 * 0.5 a point");
    // Raw animation of nothing: no scroll, even scaled.
    let still = H2ContrailAt {
        def: Arc::new(H2ContrailDef {
            scroll: [0.0, 0.0],
            ..(*at.def).clone()
        }),
        ..at.clone()
    };
    let mut field = H2ContrailField::default();
    field.advance(std::slice::from_ref(&still), |_| Some(&half), None, 1.0, 0);
    assert_eq!(field.running[0].scroll, [0.0, 0.0]);
}

/// WP15-a-S3-03: the point generation rate scales by the function
/// value where its scale flag is set, and not where it is not.
#[test]
fn a_contrail_lets_go_at_its_scaled_rate() {
    let points_at = |scaled: bool| {
        let mut at = contrail(0, "half");
        let def = Arc::make_mut(&mut at.def);
        def.rate = 10.0;
        def.states = vec![state(100.0, 0.0), state(0.0, 0.0)];
        def.scales.rate = scaled;
        let half = FunctionValues::from([("half".to_owned(), 0.5)]);
        let mut field = H2ContrailField::default();
        field.advance(&[at], |_| Some(&half), None, 0.0, 0);
        field.running[0].points.len()
    };
    let (scaled, unscaled) = (points_at(true), points_at(false));
    assert!((19..=23).contains(&scaled), "5 a second over the pre-roll: {scaled}");
    assert!((39..=43).contains(&unscaled), "10 a second: {unscaled}");
}

/// WP15-a-S4-02: a contrail starts at frame 0 of a sequence of the tag's
/// range, steps at the animation rate while its texture animates, and
/// shows that frame's image.
#[test]
fn a_contrail_steps_through_its_sequence() {
    let mut at = contrail(0, "");
    let def = Arc::make_mut(&mut at.def);
    def.sequences = vec![[0, 1], [1, 4]];
    def.first_sequence = 1;
    def.sequence_count = 1;
    def.animation_rate = 10.0;
    def.scroll = [0.0, 1.0];
    let mut field = H2ContrailField::default();
    field.advance(std::slice::from_ref(&at), |_| None, None, 0.0, 0);
    let image = field.image(0, &at);
    assert!((1..5).contains(&image), "an image of sequence 1, not image 0: {image}");
    let first = field.running[0].sequence;
    field.advance(std::slice::from_ref(&at), |_| None, None, 0.15, 0);
    assert_ne!(field.running[0].sequence.frame, first.frame, "it stepped");
    // Without texture animation it holds its frame (0x1C0536).
    let still = H2ContrailAt {
        def: Arc::new(H2ContrailDef {
            scroll: [0.0, 0.0],
            ..(*at.def).clone()
        }),
        ..at.clone()
    };
    let mut field = H2ContrailField::default();
    field.advance(std::slice::from_ref(&still), |_| None, None, 0.0, 0);
    let held = field.running[0].sequence;
    field.advance(std::slice::from_ref(&still), |_| None, None, 0.15, 0);
    assert_eq!(field.running[0].sequence, held);
    assert_eq!(held.frame, 0);
}

/// WP15-a-S7-02: turning off lets go exactly one point, of no density,
/// and an off contrail owes nothing for the time it was off.
#[test]
fn turning_off_lets_go_one_point_of_no_density() {
    let mut at = contrail(0, "on");
    let def = Arc::make_mut(&mut at.def);
    def.rate = 0.3;
    def.states = vec![state(100.0, 0.0), state(0.0, 0.0)];
    let on = FunctionValues::from([("on".to_owned(), 1.0)]);
    let off = FunctionValues::from([("on".to_owned(), 0.0)]);
    let contrails = [at];
    let mut field = H2ContrailField::default();
    field.advance(&contrails, |_| Some(&on), None, 0.0, 0);
    let before = field.running[0].points.len();
    field.advance(&contrails, |_| Some(&off), None, 1.0 / 60.0, 0);
    let running = &field.running[0];
    assert_eq!(running.points.len(), before + 1);
    assert_eq!(running.points[0].scale, 0.0);
    field.advance(&contrails, |_| Some(&off), None, 3.0, 0);
    assert_eq!(field.running[0].points.len(), before + 1, "nothing while off");
    // A point every 3.3 s, the next under 2.7 s away when it went off:
    // the 3 s off would have brought it due had the countdown run.
    field.advance(&contrails, |_| Some(&on), None, 3.0 + 1.0 / 60.0, 0);
    assert_eq!(
        field.running[0].points.len(),
        before + 2,
        "turning on lets go one, and owes nothing for the 3 s off"
    );
}

/// WP15-a-S7-03: a frame's points spread from the head to the marker:
/// 120 a second at 60 a second on a marker moving a unit a frame lands
/// them half a unit apart. Each lives a second, so the pre-roll leaves
/// the 256-point pool room for the frame's new ones.
#[test]
fn a_frames_points_spread_toward_the_marker() {
    let mut at = contrail(0, "");
    let def = Arc::make_mut(&mut at.def);
    def.rate = 120.0;
    def.states = vec![state(1.0, 0.0), state(0.0, 0.0)];
    def.speed = [0.0, 0.0];
    let mut field = H2ContrailField::default();
    let step = 1.0 / 60.0;
    // Node 0's rows, carrying it a unit along x each frame.
    let bones_at = |x: f32| [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let mut time = 0.0;
    let bones = bones_at(0.0);
    field.advance(std::slice::from_ref(&at), |_| None, Some(&bones[..]), time, 0);
    for frame in 1..4 {
        time += step;
        let bones = bones_at(frame as f32);
        field.advance(std::slice::from_ref(&at), |_| None, Some(&bones[..]), time, 0);
    }
    // Two or so a frame: the newest on the marker, the one before part
    // way back to the last frame's head -- not both on the marker.
    let points = &field.running[0].points;
    assert_eq!(points[0].place[0], 3.0);
    let gap = points[0].place[0] - points[1].place[0];
    assert!(gap > 0.2 && gap < 0.8, "{gap}");
}

/// A contrail at `object`, scaled by `scale_by` if it has one.
fn contrail(object: u8, scale_by: &str) -> H2ContrailAt {
    H2ContrailAt {
        object,
        only_under: None,
        node: 0,
        position: [0.0; 3],
        forward: [1.0, 0.0, 0.0],
        scale_by: scale_by.to_owned(),
        change_color: None,
        def: Arc::new(H2ContrailDef {
            rate: 30.0,
            speed: [1.0, 1.0],
            cone: 0.0,
            scales: ContrailScales::default(),
            shape: None,
            repeats: [1.0, 1.0],
            scroll: [0.0, 0.0],
            animation_rate: 0.0,
            sequences: Vec::new(),
            first_sequence: 0,
            sequence_count: 0,
            first_point_unfaded: false,
            last_point_unfaded: false,
            edge_fades_slowly: false,
            fade_mode: FadeMode::None,
            blend: blend_named(""),
            own_color: false,
            states: vec![state(1.0, 0.2), state(0.0, 0.0)],
            frames: Vec::new(),
        }),
    }
}

const SMOKE: LoadedPointPhysics = LoadedPointPhysics {
    mass: 0.001 * MASS_OF_DENSITY,
    density: 0.001,
    air_friction: 10.0,
    no_gravity: false,
};

fn state(duration: f32, transition: f32) -> PointState {
    PointState {
        duration: [duration; 2],
        transition: [transition; 2],
        physics: Some(SMOKE),
        width: 0.1,
        colors: [[0.0; 4], [1.0; 4]],
        scaled: [false, false, false, false, false, true],
    }
}

fn fresh() -> Point {
    Point::new([0.0; 3], [1.0, 0.0, 0.0], 0.5)
}

#[test]
fn a_point_holds_moves_on_and_ends_at_the_last_state() {
    let states = [state(0.0, 1.0), state(0.0, 0.0)];
    let (mut point, mut random) = (fresh(), 1);
    step_point(&mut point, &states, 0.1, &mut random);
    assert!(
        point.moving_on,
        "a state of no duration goes straight to its way out"
    );
    assert_eq!(point.state, 0);
    for _ in 0..12 {
        step_point(&mut point, &states, 0.1, &mut random);
    }
    assert!(point.done, "and the last state has nowhere to go");
}

#[test]
fn a_first_update_leaves_a_point_where_it_was_let_go() {
    let states = [state(1.0, 1.0), state(0.0, 0.0)];
    let (mut point, mut random) = (fresh(), 1);
    step_point(&mut point, &states, 0.1, &mut random);
    assert_eq!(point.place, [0.0; 3]);
    step_point(&mut point, &states, 0.1, &mut random);
    assert!(point.place[0] > 0.0);
}

#[test]
fn what_has_no_physics_stays_where_it_was_let_go() {
    let mut still = state(1.0, 1.0);
    still.physics = None;
    let states = [still, state(0.0, 0.0)];
    let (mut point, mut random) = (fresh(), 1);
    for _ in 0..3 {
        step_point(&mut point, &states, 0.1, &mut random);
    }
    assert_eq!(point.place, [0.0; 3]);
}

#[test]
fn smoke_lighter_than_air_rises_and_what_is_heavier_falls() {
    let rise = |physics: LoadedPointPhysics| {
        let (mut place, mut velocity) = ([0.0; 3], [0.0; 3]);
        for _ in 0..30 {
            physics.step(&mut place, &mut velocity, 0.05, 1.0 / 30.0);
        }
        place[2]
    };
    assert!(rise(SMOKE) > 0.0);
    assert!(
        rise(LoadedPointPhysics {
            density: 1.0,
            mass: MASS_OF_DENSITY,
            ..SMOKE
        }) < 0.0
    );
    assert_eq!(
        rise(LoadedPointPhysics {
            no_gravity: true,
            ..SMOKE
        }),
        0.0
    );
}

#[test]
fn friction_takes_up_what_a_point_was_thrown_with() {
    let (mut place, mut velocity) = ([0.0; 3], [1.0, 0.0, 0.0]);
    SMOKE.step(&mut place, &mut velocity, 0.05, 1.0 / 30.0);
    assert!(velocity[0] < 1.0 && velocity[0] > 0.0);
    let free = LoadedPointPhysics {
        air_friction: 0.0,
        ..SMOKE
    };
    let mut velocity = [1.0, 0.0, 0.0];
    free.step(&mut place, &mut velocity, 0.05, 1.0 / 30.0);
    assert_eq!(velocity[0], 1.0);
}

#[test]
fn a_range_is_scaled_only_where_the_tag_says() {
    let plain = [false; 6];
    assert_eq!(scaled_range([1.0, 3.0], plain, 0, 0.5, 0.5), 2.0);
    let lower = [true, false, false, false, false, false];
    assert_eq!(scaled_range([1.0, 3.0], lower, 0, 0.5, 0.5), 1.5);
    let delta = [false, true, false, false, false, false];
    assert_eq!(scaled_range([1.0, 3.0], delta, 0, 0.5, 0.5), 1.5);
    assert_eq!(
        scaled_range([1.0, 3.0], lower, 2, 0.5, 0.5),
        2.0,
        "the transition's flags are its own"
    );
}

#[test]
fn a_shape_comes_from_its_render_type_and_the_unsupported_have_none() {
    assert_eq!(ContrailShape::named("vertical orientation"), Some(ContrailShape::Vertical));
    assert_eq!(ContrailShape::named("media mapped"), Some(ContrailShape::Horizontal));
    assert_eq!(ContrailShape::named("viewer facing"), Some(ContrailShape::ViewerFacing));
    assert_eq!(ContrailShape::named("parallel orientation"), None);
}

#[test]
fn a_blend_comes_from_its_option_name() {
    assert_eq!(blend_named("add"), AlphaBlendMode::Additive);
    assert_eq!(blend_named("alpha blend"), AlphaBlendMode::AlphaBlend);
    assert_eq!(blend_named("alpha-multiply add"), AlphaBlendMode::PreMultipliedAlpha);
    assert_eq!(blend_named("multiply"), AlphaBlendMode::Multiply);
    assert_eq!(blend_named("double multiply"), AlphaBlendMode::DoubleMultiply);
    assert_eq!(blend_named("component max"), AlphaBlendMode::Maximum);
    assert_eq!(blend_named("none"), AlphaBlendMode::Opaque);
    for unmatched in ["subtract", "component min", "constant color blend", "inverse constant color blend"] {
        assert_eq!(blend_named(unmatched), AlphaBlendMode::AlphaBlend, "{unmatched}");
    }
}

#[test]
fn color_is_scaled_where_the_tag_says() {
    let states = [state(1.0, 1.0), state(0.0, 0.0)];
    let (mut point, mut random) = (fresh(), 1);
    step_point(&mut point, &states, 0.01, &mut random);
    assert_eq!(point_look(&point, &states).1, [0.5; 4]);
    let mut plain = state(1.0, 1.0);
    plain.scaled = [false; 6];
    assert_eq!(
        point_look(&point, &[plain, plain]).1,
        [1.0; 4],
        "the upper bound, without"
    );
}
