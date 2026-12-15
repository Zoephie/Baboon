//! Halo 2's, Halo 3's and Reach's cloth (Halo 4 runs Reach's): a sheet of
//! points kept apart by links, pinned to markers and blown by the wind. The tag
//! holds only the sheet's size; `tool.exe` works the rest out, so it is worked
//! out here the same way.
//!
//! Moved to `blam_sim::objects::cloth`.

#[allow(unused_imports)]
#[allow(unused_imports)]
use blam_sim::objects::cloth::*;
mod geometry;
pub(in crate::app::model_preview) use geometry::*;
#[cfg(test)]
mod tests;
