//! The test binary's allocator: the system's, counting this thread's allocations so the
//! frame harness can report how many a frame made.
//!
//! Frames cost well under a millisecond, so a change that only saves allocations does
//! not show above the noise in time; a count does, and it does not depend on the
//! machine. Per thread, so tests running on other threads do not disturb a count.
//! The same shape as the engine's `borrowed_option_reads` test allocator.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};

struct Counting;

// Only enable in a single-test process. These count requested Rust bytes,
// excluding allocator slack, mapped files, driver and foreign allocations.
// Keep the net signed: the test may free storage from before the baseline.
static TRACK: AtomicBool = AtomicBool::new(false);
static NET: AtomicIsize = AtomicIsize::new(0);
static HIGH: AtomicIsize = AtomicIsize::new(0);

pub(super) fn start_byte_trace() {
    TRACK.store(true, Relaxed);
}

pub(super) fn requested_bytes() -> (isize, isize) {
    (NET.load(Relaxed), HIGH.load(Relaxed))
}

#[inline]
fn change(bytes: isize) {
    if TRACK.load(Relaxed) {
        let now = NET.fetch_add(bytes, Relaxed).wrapping_add(bytes);
        if now > HIGH.load(Relaxed) {
            HIGH.fetch_max(now, Relaxed);
        }
    }
}

thread_local! {
    pub(in crate::app) static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: every call forwards to `System` unchanged; the count is a thread-local `Cell`
// with a const initializer and no destructor, which never allocates.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|count| count.set(count.get() + 1));
        // SAFETY: the caller's contract is `System`'s.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            change(layout.size() as isize);
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|count| count.set(count.get() + 1));
        // SAFETY: as for `alloc`.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            change(layout.size() as isize);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        change(-(layout.size() as isize));
        // SAFETY: `ptr` came from this allocator, which is `System`'s.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.with(|count| count.set(count.get() + 1));
        // SAFETY: as for `dealloc`.
        let ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !ptr.is_null() {
            change(new_size as isize - layout.size() as isize);
        }
        ptr
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The allocator counts what this thread asks for, and only that: a disagreeing case
/// for every "this frame allocated N" the harness reports.
#[test]
fn allocations_on_this_thread_are_counted_and_other_threads_are_not() {
    let before = ALLOCATIONS.with(Cell::get);
    let boxed = std::hint::black_box(Box::new([0u8; 64]));
    let mut grown = std::hint::black_box(Vec::<u8>::with_capacity(1));
    grown.extend_from_slice(&[1; 100]);
    let mine = ALLOCATIONS.with(Cell::get) - before;
    assert!(mine >= 3, "a box, a vec and its growth made {mine} allocations");
    drop((boxed, grown));

    let before = ALLOCATIONS.with(Cell::get);
    let other = std::thread::spawn(|| {
        let before = ALLOCATIONS.with(Cell::get);
        let strings: Vec<String> = (0..50).map(|n| n.to_string()).collect();
        std::hint::black_box(strings);
        ALLOCATIONS.with(Cell::get) - before
    });
    // Joining hands the result back without allocating on this thread past the spawn.
    let theirs = other.join().unwrap();
    assert!(theirs >= 50, "the other thread counted {theirs}");
    let after_spawn = ALLOCATIONS.with(Cell::get) - before;
    assert!(after_spawn < 50, "the other thread's 50 strings leaked into this count ({after_spawn})");
}
