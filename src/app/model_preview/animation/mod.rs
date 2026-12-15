//! Animation playback for the `.model` preview: listing the linked graph's
//! animations, decoding a selection into per-node frames off the UI thread,
//! and sampling the current time into GPU skinning matrices. Geometry,
//! rendering, and the panel presentation belong elsewhere.

/// Reach's blend screens: the aim, look and other pose overlays laid over an
/// action.
#[cfg(test)]
mod blend_screens;
/// Inverse kinematics: a held weapon's hand, Reach's chains and Halo 4's
/// IK sets.
#[cfg(test)]
mod ik;

#[allow(unused_imports)]
use blam_sim::animations::animation_pose::*;
#[cfg(test)]
mod shot_pose;
#[cfg(test)]
pub(in crate::app::model_preview) use shot_pose::*;
#[allow(unused_imports)]
use blam_sim::animations::animation_playback::*;
mod skinning;
pub(in crate::app::model_preview) use skinning::*;
mod decode;
pub(in crate::app::model_preview) use decode::{RestOverlay, decode_held_animation, decode_overlays_at_rest, lay_overlay_frame};
mod graph;
pub(in crate::app::model_preview) use graph::list_model_animations;
#[cfg(test)]
mod tests;
mod worker;
#[cfg(test)]
pub(in crate::app::model_preview) use worker::resume_or_start;
