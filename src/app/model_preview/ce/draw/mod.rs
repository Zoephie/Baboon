//! Halo CE's effect drawing: the sprite groups its particles, contrails,
//! lightning and glows sort into, and the effect program they draw with.

mod sort;
pub(in crate::app::model_preview) use sort::*;
mod running;
pub(in crate::app::model_preview) use running::*;
