//! Reach's NEW blend screens: the aim, look and other pose overlays a
//! data-driven graph lays over an action, each a yaw and pitch turned into up
//! to three weighted frames of an overlay. The preview holds a unit at rest,
//! aiming and looking dead ahead. See `docs/reach-preview-research/blend_screens.md`.
//!
//! Moved to `blam_sim::animations::blend_screens_reach`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::animations::blend_screens_reach::*;

mod own_tests;
