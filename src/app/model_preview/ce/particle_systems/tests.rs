use super::*;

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
