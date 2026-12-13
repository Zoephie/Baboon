//! Attached effects, as Halo 3's `effect_new_looping` runs them on an object at
//! rest: what each event's parts are, and where they go. Halo 2, Halo 3, ODST,
//! Reach and Halo 4 read and time their effect parts through these.
//!
//! Moved to `blam_sim::effects::effects`.

#[allow(unused_imports)]
pub use blam_sim::effects::effects::*;
#[cfg(test)]
mod tests;
