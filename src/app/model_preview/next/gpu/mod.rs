//! The wgpu toolkit: device, targets, textures, samplers, the per-frame
//! uniform ring, the pipeline cache, read-back and error scopes. Clip space
//! follows OpenGL (`FrontFace::Cw`), depth is reversed. Owned by B-1.

pub mod buffer;
pub mod device;
pub mod errors;
pub mod pipeline;
pub mod readback;
pub mod sampler;
pub mod targets;
pub mod texture;

pub use buffer::FrameUniforms;
pub use device::Gpu;
pub use errors::{GpuError, UploadError, with_error_scope};
pub use pipeline::{
    BlendKey, CompareKey, CullKey, DepthBiasKey, PassState, PipelineCache, PipelineDesc, PipelineKey, PipelineState,
    PolygonKey, ShaderId, StencilKey, TargetSetId, VertexLayoutId,
};
pub use readback::{read_back_rgba8, read_back_rgba16f};
pub use sampler::{Filter, SamplerCache, SamplerState};
pub use targets::{DEPTH_CLEAR, DEPTH_COMPARE, DEPTH_FORMAT, SceneTargets, TargetPool};
pub use texture::{GpuTexture, TextureKind, TextureUpload, upload_texture};
