//! Materials and the passes they draw with. Phase 1 has only
//! [`PlainMaterial`](crate::app::model_preview::next::stages::plain::PlainMaterial);
//! each game implements [`MaterialPasses`] in Phase 2. Owned by B-2.

use std::sync::Arc;

use crate::app::model_preview::next::cache::textures::{TextureKey, TextureSource};
use crate::app::model_preview::next::gpu::{PassState, SamplerState, ShaderId, VertexLayoutId};
use crate::core::shader_interface::WgpuInterface;

/// A material's index in [`Scene::materials`](super::Scene::materials).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MaterialId(pub u32);

/// A render-method entry point (`albedo`, `static_per_pixel`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EntryName(pub &'static str);

/// A vertex type.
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

/// A transparent's sort layer: lower layers draw first. Halo 3 onwards
/// use `e_transparent_sort_layer` (Ares `render/render_transparents.h:14`:
/// 1 pre, 2 normal, 3 post); Halo 2's node layers are 0 to 3 (1-h2-level
/// §2.5, `M 0x6BD3F0`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SortLayer(pub u8);

impl SortLayer {
    pub const PRE: SortLayer = SortLayer(1);
    pub const NORMAL: SortLayer = SortLayer(2);
    pub const POST: SortLayer = SortLayer(3);
}

/// A texture a pass samples, in binding order (texture `i` at
/// [`texture_binding`](crate::core::shader_interface::texture_binding)`(i)`).
#[derive(Clone)]
pub struct MaterialTexture {
    pub key: TextureKey,
    pub sampler: SamplerState,
    /// Where its pixels come from, again after an eviction.
    pub source: Arc<dyn TextureSource>,
}

impl std::fmt::Debug for MaterialTexture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MaterialTexture").field("key", &self.key).field("sampler", &self.sampler).finish()
    }
}

/// What a material draws for each entry point and vertex type.
pub trait MaterialPasses: Send + Sync {
    /// The pass for `entry` on `vertex`, or `None` where the material has
    /// none.
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef>;

    /// The textures `entry`'s pass samples, in binding order.
    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        let _ = entry;
        Vec::new()
    }

    /// The material's part of `entry`'s uniform block (std140), placed
    /// after the renderer's per-draw header.
    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        let _ = entry;
        Vec::new()
    }

    /// The layer its transparent parts sort in.
    fn sort_layer(&self) -> SortLayer {
        SortLayer::NORMAL
    }

    /// The render method's sort offset: subtracted from the sort depth
    /// (`add_element`'s `offset`, Ares `render_transparents.cpp:160`).
    fn sort_offset(&self) -> f32 {
        0.0
    }
}

/// A scene's material.
pub struct MaterialEntry {
    pub passes: Arc<dyn MaterialPasses>,
}
