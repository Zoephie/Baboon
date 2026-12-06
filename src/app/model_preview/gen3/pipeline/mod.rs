//! Halo 3's objects, as `render_objects` draws them: an albedo pass that lays
//! albedo and normal into targets, a lit pass reading them back into an HDR
//! accumulation target, and the final composite's tone curve onto the scene.

use crate::app::model_preview::common::sprites::layered_distance;
use crate::app::model_preview::gl::pass_state::PassState;
use crate::app::model_preview::gl::program::Linked;
use crate::app::model_preview::gl::screen::screen_program;
use crate::app::model_preview::gl::target::{Made, Sampling, Texels};
use super::prt::{Gen3PrtKind, second_order_rotation};
use super::render::{Gen3Batch, Gen3BatchRef, Gen3Cx, Gen3Game};
use super::sprites::SpriteStage;

use super::shaders::{
    Gen3Animated, Gen3Animation, Gen3Blend, Gen3Dialect, Gen3Material, Gen3ObjectShield, Gen3Pass,
    Gen3ShieldSettings, Gen3Value,
};

use crate::app::model_preview::common::view::camera_view_frame;
use crate::app::model_preview::gl::buffer::model_draw_range;
use crate::app::model_preview::gl::texture::upload_image_linear;
use super::state::Gen3State;

/// The GL context, frame and render slot a pipeline stage draws into, which
/// every stage passes on together.
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct FrameSlot<'a> {
    pub(in crate::app::model_preview) gl: &'a eframe::glow::Context,
    pub(in crate::app::model_preview) frame: &'a crate::app::model_preview::frame::ModelGpuFrame,
    pub(in crate::app::model_preview) slot: usize,
}
use crate::app::model_preview::common::image::ImageTexels;
use crate::core::hlsl::parse::{Scalar, TextureKind, Type};

mod targets;
pub(in crate::app::model_preview) use targets::*;
mod programs;
pub(in crate::app::model_preview) use programs::*;
mod uniforms;
pub(in crate::app::model_preview) use uniforms::*;
mod exposure;
pub(in crate::app::model_preview) use exposure::*;
mod lighting;
pub(in crate::app::model_preview) use lighting::*;
mod blend;
pub(in crate::app::model_preview) use blend::*;
mod hooks;
mod sort;
pub(in crate::app::model_preview) use sort::BatchCentroids;
pub(in crate::app::model_preview) use hooks::*;
mod stages;
pub(in crate::app::model_preview) use stages::*;
mod finish;
pub(in crate::app::model_preview) use finish::*;
#[cfg(test)]
mod tests;
