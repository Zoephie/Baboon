//! Halo CE's object functions: the `A out` to `D out` a shader's animation,
//! fade and meter sources read, for an object at rest in a preview.
//!
//! `object_compute_function_values`, from inputs as the `*_export_function_values`
//! leave them on an undamaged object nothing is using. What it precomputes
//! comes from no code in reach: `rate`, the bounds' default and the step size
//! are as Xbox maps have them baked, against their fields.
//!
//! Moved to `blam_sim::effects::halo1::functions`.

#[allow(unused_imports)]
pub use blam_sim::effects::halo1::functions::*;
#[cfg(test)]
mod own_tests;
