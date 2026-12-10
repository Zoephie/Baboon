//! Samplers, shared by state. Owned by B-1.

use std::sync::Arc;

use super::device::Gpu;

/// A texture filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Filter {
    Point,
    Bilinear,
    Trilinear,
    Anisotropic,
}

/// A sampler's state; the cache keys it by its bits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SamplerState {
    pub address: [wgpu::AddressMode; 3],
    pub filter: Filter,
    pub anisotropy: u16,
    pub border: Option<[f32; 4]>,
}

/// Samplers by state. Fields: B-1.
#[derive(Default)]
pub struct SamplerCache {}

impl SamplerCache {
    /// The sampler for `state`, made on first use.
    pub fn get(&mut self, gpu: &Gpu, state: SamplerState) -> Arc<wgpu::Sampler> {
        let _ = (gpu, state);
        todo!("B-1")
    }
}
