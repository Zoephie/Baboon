//! Render pipelines by key, built on worker threads: a cold compile costs
//! about 124 ms, so the UI thread never waits on one. Owned by B-1.

use std::sync::Arc;

use super::device::Gpu;

/// A translated shader stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShaderId(pub u64);

/// A vertex buffer layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VertexLayoutId(pub u32);

/// A set of colour and depth target formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TargetSetId(pub u32);

/// A colour target's blend state, packed. Encoding: B-1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct BlendKey(pub u32);

/// A depth compare function, packed. Encoding: B-1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct CompareKey(pub u8);

/// Stencil state, packed. Encoding: B-1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct StencilKey(pub u64);

/// Face culling. Encoding: B-1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct CullKey(pub u8);

/// Depth bias, packed. Encoding: B-1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct DepthBiasKey(pub u64);

/// Fill or line. Encoding: B-1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PolygonKey(pub u8);

/// A pass's fixed-function state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct PassState {
    pub blend: [BlendKey; 4],
    pub depth_write: bool,
    pub depth_compare: CompareKey,
    pub stencil: StencilKey,
    pub cull: CullKey,
    pub bias: DepthBiasKey,
    pub polygon: PolygonKey,
    pub write_mask: [u8; 4],
}

/// Everything a render pipeline is made from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PipelineKey {
    pub vertex: ShaderId,
    pub fragment: Option<ShaderId>,
    pub layout: VertexLayoutId,
    pub targets: TargetSetId,
    pub state: PassState,
}

/// What a worker builds a pipeline from. Fields: B-1.
#[derive(Default)]
pub struct PipelineDesc {}

/// A pipeline's state in the cache.
#[derive(Clone)]
pub enum PipelineState {
    Ready(Arc<wgpu::RenderPipeline>),
    Pending,
    Failed(String),
}

/// Pipelines by key, built by worker threads (8 by default) from a channel
/// of requests. Fields: B-1.
pub struct PipelineCache {}

impl PipelineCache {
    pub fn new(gpu: &Gpu, threads: usize) -> Self {
        let _ = (gpu, threads);
        todo!("B-1")
    }

    /// The pipeline for `key`, or `Pending` while a worker builds it from
    /// `build`.
    pub fn get_or_request(&self, key: &PipelineKey, build: impl FnOnce() -> PipelineDesc + Send + 'static) -> PipelineState {
        let _ = (key, build);
        todo!("B-1")
    }

    /// Requests not yet built.
    pub fn pending(&self) -> usize {
        todo!("B-1")
    }
}
