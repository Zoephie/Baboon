// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_sim::effects::halo1::random::CeRandom;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::function_slot_of;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag_after;
#[allow(unused_imports)]
use blam_sim::render::render_view::ViewFrame;
#[allow(unused_imports)]
use blam_sim::render::render_view::posed_on;
#[allow(unused_imports)]
use blam_sim::effects::halo1::blend::FramebufferBlend;
#[allow(unused_imports)]
use blam_sim::effects::halo1::sprite_sheet::CeSecondaryDraw;
#[allow(unused_imports)]
use blam_sim::effects::halo1::sprite_sheet::CeSecondaryMap;
#[allow(unused_imports)]
use blam_sim::effects::halo1::sprite_sheet::CeSpriteSheet;
#[allow(unused_imports)]
use blam_sim::effects::halo1::sprite_sheet::read_secondary_map;
#[allow(unused_imports)]
use blam_sim::effects::halo1::sprite_sheet::read_sprite_sheet;
#[allow(unused_imports)]
use blam_sim::math::real_math::cross;
#[allow(unused_imports)]
use blam_sim::math::real_math::dot;
#[allow(unused_imports)]
use blam_sim::math::real_math::unit_or_unchanged;
#[allow(unused_imports)]
use blam_sim::physics::point_physics::PointPhysics;
#[allow(unused_imports)]
use blam_sim::effects::halo1::particle_systems::read::*;
#[allow(unused_imports)]
use blam_sim::effects::halo1::particle_systems::sim::*;
#[allow(unused_imports)]
use blam_sim::effects::halo1::particle_systems::draw::*;


#[test]
fn states_end_go_round_or_come_back_as_the_flags_say() {
    let mut forward = true;
    assert_eq!(next_state(0, &mut forward, 3, false, false), Some(1));
    assert_eq!(next_state(2, &mut forward, 3, false, false), None);
    assert_eq!(next_state(2, &mut forward, 3, true, false), Some(0));
    assert!(forward);
    assert_eq!(next_state(2, &mut forward, 3, true, true), Some(1));
    assert!(!forward);
    assert_eq!(next_state(1, &mut forward, 3, true, true), Some(0));
    assert_eq!(next_state(0, &mut forward, 3, true, true), Some(1));
    assert!(forward);
}

/// One state machine steps types and particles alike: a state owed time
/// passes into its transition for its transition time, the transition into
/// the next state for that state's duration, and the last state, not
/// looping, out of all of them.
#[test]
fn a_state_runs_into_its_transition_then_the_next_state() {
    let (mut state, mut transition, mut forward) = (Some(0), None, true);
    let (mut time_left, mut length) = (-0.5, 0.0);
    let mut heard = Vec::new();
    // Fixed bounds, so the random draws give exactly them: a transition
    // takes 1, a state 2.
    let bounds = |_at: usize, into_transition: bool| {
        if into_transition { [1.0, 1.0] } else { [2.0, 2.0] }
    };
    let mut step = |owed: f32, heard: &mut Vec<Option<usize>>| {
        time_left -= owed;
        advance_state(
            &mut StateRun {
                state: &mut state,
                transition: &mut transition,
                forward: &mut forward,
                time_left: &mut time_left,
                length: &mut length,
            },
            &StateList {
                count: 2,
                looping: false,
                bounce: false,
                bounds,
            },
            &mut CeRandom(1),
            |entered, _| heard.push(entered),
        );
        (state, transition, time_left)
    };
    // Half a second owed: into the transition to state 1, half of it left.
    assert_eq!(step(0.0, &mut heard), (Some(0), Some(1), 0.5));
    // A whole second more: into state 1, for 2 less the half owed.
    assert_eq!(step(1.0, &mut heard), (Some(1), None, 1.5));
    // Two more: state 1 is the last, so out of every state.
    assert_eq!(step(2.0, &mut heard).0, None);
    assert_eq!(heard, [Some(1), None, None]);
}

/// `particle_system_new_particle_jet` adds the system's velocity before it
/// crosses for the axis: with no spread, a jet straight along the forward
/// has a zero axis on its own, and only the system's velocity turns it.
#[test]
fn a_jet_works_out_its_axis_after_adding_the_system_velocity() {
    let forward = [1.0, 0.0, 0.0];
    let system = [0.0, 0.0, 2.0];
    // 30 a second is one a tick; no spread, flat (upright 0).
    let (place, velocity, axis) = jet(
        [30.0, 0.0, 0.0],
        [5.0, 6.0, 7.0],
        forward,
        system,
        &mut CeRandom(1),
    );
    assert_eq!(place, [5.0, 6.0, 7.0]);
    let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5);
    assert!(close(velocity, [1.0, 0.0, 2.0]), "{velocity:?}");
    // cross(forward, velocity) with the system's velocity in it.
    assert!(close(axis, [0.0, -2.0, 0.0]), "{axis:?}");
}

/// Seen from behind with sprites animating sideways, sprite 0 asks
/// `build_sprite` for sprite `count`, one past the sequence. The game wraps
/// nothing there and draws no sprite, so the sheet hands back no corners.
#[test]
fn a_sideways_sprite_0_seen_from_behind_draws_nothing_as_in_the_game() {
    use blam_sim::effects::halo1::sprite_sheet::CeSpriteFrame;
    use blam_sim::effects::halo1::sprite_sheet::SpritePlaced;
    let frame = CeSpriteFrame {
        rect: [0.0, 1.0, 0.0, 1.0],
        registration: [0.5, 0.5],
        image: 0,
    };
    let sheet = CeSpriteSheet {
        sizes: vec![[16.0, 16.0]],
        sequences: vec![vec![frame], vec![frame; 4]],
        images: vec![None],
    };
    let count = sheet.count(1);
    let at = sideways_sprite(count, 0.0, 0, -0.5);
    assert_eq!(at, 4);
    let view = ViewFrame {
        eye: [0.0; 3],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, -1.0, 0.0],
        up: [0.0, 0.0, 1.0],
    };
    let placed = SpritePlaced {
        center: [4.0, 0.0, 0.0],
        rotation: 0.0,
        scale: 1.0,
        mirror: false,
    };
    assert!(sheet.corners(1, at as usize, placed, &view).is_none());
    // The last sprite of the sequence still draws, so the sheet is sound.
    assert!(sheet.corners(1, 3, placed, &view).is_some());
}
