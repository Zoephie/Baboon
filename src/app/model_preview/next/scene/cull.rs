//! Culling: frustum, distance, and the portal walk's cluster volumes.
//! Owned by B-2.

use super::Scene;
use crate::app::model_preview::next::camera::View;

/// The portal walk's result as culling reads it. Fields: B-2.
#[derive(Debug, Clone, Default)]
pub struct VisibilityRegionView {}

/// What survives culling.
#[derive(Debug, Clone, Default)]
pub struct VisibleSet {
    /// Instance index and fade.
    pub instances: Vec<(u32, f32)>,
    pub objects: Vec<u32>,
}

/// The instances and objects of `scene` visible from `view`, within
/// `region` where given.
pub fn cull(scene: &Scene, view: &View, region: Option<&VisibilityRegionView>) -> VisibleSet {
    let _ = (scene, view, region);
    todo!("B-2")
}
