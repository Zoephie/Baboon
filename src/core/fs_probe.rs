//! File-system questions asked from code a frame can reach, counted under `cfg(test)`.
//!
//! A stat is cheap on a local SSD and a stall on a network drive, so a draw that asks
//! one per frame is a frame-time bug that no timing on a developer machine will show.
//! Routing those questions through here lets the whole-app frame harness count them
//! ([`DISK_PROBES`]) and assert a warm frame asked none, the way it counts rows laid
//! out. In a release build each function is the `std` call it wraps and nothing more.
//!
//! Only the questions some draw-reachable caller asks are here; a site that moves onto
//! this module brings the wrapper it needs.

use std::path::Path;

// How many file-system probes this thread made, under `cfg(test)` only. Per thread, like
// the frame harness's other work counters, so a parallel test cannot move the number a
// frame is being judged by.
#[cfg(test)]
thread_local! {
    pub(crate) static DISK_PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counted only under `cfg(test)`; a release build pays nothing for the measurement.
#[inline]
fn note_probe() {
    #[cfg(test)]
    DISK_PROBES.with(|probes| probes.set(probes.get() + 1));
}

/// [`Path::is_dir`], counted.
#[inline]
pub(crate) fn is_dir(path: &Path) -> bool {
    note_probe();
    path.is_dir()
}

/// [`Path::is_file`], counted.
#[inline]
pub(crate) fn is_file(path: &Path) -> bool {
    note_probe();
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probes() -> usize {
        DISK_PROBES.with(std::cell::Cell::get)
    }

    /// Each wrapper counts one probe per call, whatever the answer: a missing path costs
    /// the same stat as a present one.
    #[test]
    fn every_probe_is_counted_whether_or_not_the_path_exists() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let before = probes();
        assert!(is_dir(here));
        assert!(!is_file(here));
        assert!(!is_dir(&here.join("no-such-folder-for-fs-probe")));
        assert_eq!(probes() - before, 3);
    }
}
