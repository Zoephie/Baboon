//! One frame rendered windowless and read back. Owned by B-1.

use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::scene::Scene;
use crate::app::model_preview::next::stages::{FrameDesc, FrameStats};

/// A frame's pixels and counts.
pub struct Shot {
    pub ldr: Vec<u8>,
    pub hdr: Vec<u16>,
    pub stats: FrameStats,
}

/// Render `frame` of `scene` from `view` at `size`.
pub fn shoot(scene: &Scene, frame: &FrameDesc, view: &View, size: [u32; 2]) -> Shot {
    let _ = (scene, frame, view, size);
    todo!("B-1")
}
