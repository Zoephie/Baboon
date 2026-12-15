//! A thing made on first use that may fail to make: a GL program, target or
//! writer a driver might refuse. Once making it failed it is not asked for
//! again, so a driver that cannot is not retried (and nothing leaks) every
//! frame. Why it failed is kept, so the frame can say so each time it
//! draws without it.
//!
//! Moved to `blam_sim::tag_files::lazy`.

#[allow(unused_imports)]
pub use blam_sim::tag_files::lazy::*;
