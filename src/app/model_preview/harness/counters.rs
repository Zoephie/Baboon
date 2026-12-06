//! Per-thread counts of the preview's per-frame work, for the frame-cost
//! harness ([`super::frame_cost`]): how often a frame asks a function's value,
//! works out what each feature shows, looks up a child system's parent track
//! or a particle's lifespan, finds an IK effector, or lays a pose edit over
//! the skeleton. Test builds only; each site adds one with [`bump`]. Per
//! thread, so tests on other threads do not disturb a count.

use std::cell::Cell;
use std::thread::LocalKey;

thread_local! {
    /// `ObjectFunctions::value` calls, every depth of a chain counted.
    pub(in crate::app::model_preview) static FUNCTION_VALUE_EVALS: Cell<u64> = const { Cell::new(0) };
    /// `FeatureShown::of` calls.
    pub(in crate::app::model_preview) static FEATURE_SHOWN_CALLS: Cell<u64> = const { Cell::new(0) };
    /// A child run's search of its parent's tracks, and `lifespan_of` calls.
    pub(in crate::app::model_preview) static PARTICLE_CHILD_LOOKUPS: Cell<u64> = const { Cell::new(0) };
    /// The entries those searches went through: a track or a live particle each.
    pub(in crate::app::model_preview) static PARTICLE_CHILD_SCANNED: Cell<u64> = const { Cell::new(0) };
    /// IK effector lookups (Reach's `effector_index`).
    pub(in crate::app::model_preview) static IK_EFFECTOR_LOOKUPS: Cell<u64> = const { Cell::new(0) };
    /// Of those, the ones the skeleton index missed, which scan the nodes by name.
    pub(in crate::app::model_preview) static IK_EFFECTOR_SCANS: Cell<u64> = const { Cell::new(0) };
    /// `pose::apply` calls.
    pub(in crate::app::model_preview) static POSE_APPLY_CALLS: Cell<u64> = const { Cell::new(0) };
}

/// Every counter, by the column name the harness writes it under.
pub(in crate::app::model_preview) const ALL: [(&str, &LocalKey<Cell<u64>>); 7] = [
    ("function_value_evals", &FUNCTION_VALUE_EVALS),
    ("feature_shown_calls", &FEATURE_SHOWN_CALLS),
    ("particle_child_lookups", &PARTICLE_CHILD_LOOKUPS),
    ("particle_child_scanned", &PARTICLE_CHILD_SCANNED),
    ("ik_effector_lookups", &IK_EFFECTOR_LOOKUPS),
    ("ik_effector_scans", &IK_EFFECTOR_SCANS),
    ("pose_apply_calls", &POSE_APPLY_CALLS),
];

/// Add one to `counter`.
pub(in crate::app::model_preview) fn bump(counter: &'static LocalKey<Cell<u64>>) {
    add(counter, 1);
}

/// Add `count` to `counter`.
pub(in crate::app::model_preview) fn add(counter: &'static LocalKey<Cell<u64>>, count: u64) {
    counter.with(|cell| cell.set(cell.get() + count));
}

/// Every counter's value now, in [`ALL`]'s order.
pub(in crate::app::model_preview) fn snapshot() -> [u64; 7] {
    ALL.map(|(_, counter)| counter.with(Cell::get))
}

/// What each counter gained since `before`.
pub(in crate::app::model_preview) fn since(before: [u64; 7]) -> [u64; 7] {
    let now = snapshot();
    std::array::from_fn(|at| now[at] - before[at])
}

/// A count is this thread's alone: one bumped here moves, and the same
/// counter bumped on another thread does not (the disagreeing case).
#[test]
fn a_count_is_this_threads_alone() {
    let before = snapshot();
    bump(&POSE_APPLY_CALLS);
    // A scoped thread, joined before the scope ends: not background work.
    std::thread::scope(|scope| {
        scope.spawn(|| {
            bump(&POSE_APPLY_CALLS);
            bump(&FUNCTION_VALUE_EVALS);
        });
    });
    let gained = since(before);
    assert_eq!(gained[6], 1, "the other thread's bump stays there");
    assert_eq!(gained[0], 0);
}
