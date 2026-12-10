//! Materials and the passes they draw with. Phase 1 has only
//! `PlainMaterial`; each game implements [`MaterialPasses`] in Phase 2.
//! Owned by B-2.

use std::sync::Arc;

use crate::app::model_preview::next::gpu::{PassState, ShaderId, VertexLayoutId};
use crate::core::shader_interface::WgpuInterface;

/// A material's index in [`Scene::materials`](super::Scene::materials).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MaterialId(pub u32);

/// A render-method entry point (`albedo`, `static_per_pixel`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EntryName(pub &'static str);

/// A vertex type. Variants beyond these: B-2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VertexKind {
    World,
    Rigid,
    Skinned,
}

/// A pass: shader pair, interface and state.
#[derive(Debug, Clone)]
pub struct PassRef {
    pub vertex: ShaderId,
    pub fragment: Option<ShaderId>,
    pub layout: VertexLayoutId,
    pub interface: Option<Arc<WgpuInterface>>,
    pub state: PassState,
}

/// What a material draws for each entry point and vertex type.
pub trait MaterialPasses: Send + Sync {
    /// The pass for `entry` on `vertex`, or `None` where the material has
    /// none.
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef>;
}

/// A scene's material.
pub struct MaterialEntry {
    pub passes: Arc<dyn MaterialPasses>,
}
