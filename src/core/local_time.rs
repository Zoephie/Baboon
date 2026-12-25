//! The local calendar used by file dates and preview function inputs.

use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn calendar(time: SystemTime) -> Option<libc::tm> {
    let seconds: libc::time_t = time.duration_since(UNIX_EPOCH).ok()?.as_secs().try_into().ok()?;
    let mut calendar = std::mem::MaybeUninit::<libc::tm>::uninit();
    #[cfg(windows)]
    // SAFETY: both pointers refer to live locals; localtime_s fills the first.
    let success = unsafe { libc::localtime_s(calendar.as_mut_ptr(), &seconds) == 0 };
    #[cfg(not(windows))]
    // SAFETY: both pointers refer to live locals; localtime_r fills the second.
    let success = unsafe { !libc::localtime_r(&seconds, calendar.as_mut_ptr()).is_null() };
    // SAFETY: the closure runs only after a successful calendar conversion.
    success.then(|| unsafe { calendar.assume_init() })
}
