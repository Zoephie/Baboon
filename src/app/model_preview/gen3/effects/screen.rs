//! Halo 3's area screen effects: what an effect does to the whole picture while
//! the camera is near it. `screen_effect_sample` folds all of them into one set
//! of settings, which the final composite applies before the tone curve.
//!
//! Moved to `blam_sim::effects::screen_effect`.

#[allow(unused_imports)]
pub use blam_sim::effects::screen_effect::*;
#[cfg(test)]
mod own_tests;
