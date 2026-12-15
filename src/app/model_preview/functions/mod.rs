//! Object functions from Halo 2 on: what shaders, attachments and effects
//! read by name. Halo 2 and the gen3 games differ only in [`FunctionRules`].
//!
//! An object's `functions` block turns the values its type exports into named
//! outputs. In a preview nothing runs, so the panel sets those inputs, and
//! each starts where an idle object leaves it.
//!
//! Moved to `blam_sim::objects::object_functions`.

#[allow(unused_imports)]
#[allow(unused_imports)]
use blam_sim::objects::object_functions::*;
mod controls;
pub(in crate::app::model_preview) use controls::*;
#[cfg(test)]
mod tests;
