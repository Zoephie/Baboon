//! Runs a frame's stages: draws instanced by (mesh, part, material) within a
//! stage, per-draw constants through dynamic offsets, transforms through one
//! storage buffer. Owned by B-2.

use super::desc::FrameDesc;
use crate::app::model_preview::next::cache::ResourceCaches;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
use crate::app::model_preview::next::scene::{Scene, VisibleSet};

/// What a frame did. Fields: B-2.
#[derive(Debug, Clone, Default)]
pub struct FrameStats {}

/// Record `frame` of `scene`'s visible set into `enc`, rendering to `out`.
#[allow(clippy::too_many_arguments, reason = "the frozen P0 signature: each is a separate owner's input")]
pub fn run_frame(
    gpu: &Gpu,
    frame: &FrameDesc,
    scene: &Scene,
    vis: &VisibleSet,
    caches: &mut ResourceCaches,
    view: &View,
    enc: &mut wgpu::CommandEncoder,
    out: &SceneTargets,
) -> FrameStats {
    let _ = (gpu, frame, scene, vis, caches, view, enc, out);
    todo!("B-2")
}
