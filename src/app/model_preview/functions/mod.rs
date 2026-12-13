//! Object functions from Halo 2 on: what shaders, attachments and effects
//! read by name. Halo 2 and the gen3 games differ only in [`FunctionRules`].
//!
//! An object's `functions` block turns the values its type exports into named
//! outputs. In a preview nothing runs, so the panel sets those inputs, and
//! each starts where an idle object leaves it.

mod read;
pub(in crate::app::model_preview) use read::*;
mod change_colors;
pub(in crate::app::model_preview) use change_colors::*;
mod controls;
mod shield;
pub(in crate::app::model_preview) use shield::*;
mod evaluate;
mod halo3;
pub(crate) use halo3::{DeviceRestValues, RestGame, halo3_rest_inputs, read_gen3_object_functions};
#[cfg(test)]
pub(crate) use halo3::halo3_test_functions;
pub(in crate::app::model_preview) use controls::*;
#[cfg(test)]
mod tests;
