//! The scene's render targets, pooled by size. Owned by B-1.

use super::texture::GpuTexture;

/// Depth with stencil, 32-bit float (not `Depth24Plus`, finding 13).
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32FloatStencil8;
/// Depth is reversed: cleared to 0, nearer is greater.
pub const DEPTH_CLEAR: f32 = 0.0;
pub const DEPTH_COMPARE: wgpu::CompareFunction = wgpu::CompareFunction::GreaterEqual;

/// One frame's targets.
pub struct SceneTargets {
    pub size: [u32; 2],
    /// `Rgba16Float`.
    pub hdr: GpuTexture,
    /// [`DEPTH_FORMAT`].
    pub depth: GpuTexture,
    /// `Rgba8Unorm`, sRGB-encoded in the last pass.
    pub ldr: GpuTexture,
}

/// Targets kept by size and format; three sizes, as the GL preview keeps.
/// Fields: B-1.
#[derive(Default)]
pub struct TargetPool {}
