//! GPU resources shared above any one preview: textures, meshes, shaders,
//! pipelines and samplers under one budget (an `Arc<Mutex<..>>` in host
//! state). Owned by B-2.

pub mod budget;
pub mod burst_tags;
pub mod meshes;
pub mod shaders;
pub mod textures;

pub use budget::Budget;
pub use meshes::MeshCache;
pub use shaders::ShaderCache;
pub use textures::TextureCache;

use crate::app::model_preview::next::gpu::{PipelineCache, SamplerCache};

/// Every cache a frame draws from.
pub struct ResourceCaches {
    pub textures: TextureCache,
    pub meshes: MeshCache,
    pub shaders: ShaderCache,
    pub pipelines: PipelineCache,
    pub samplers: SamplerCache,
    pub budget: Budget,
}
