//! The scene's render targets, pooled by size. Owned by B-1.
//!
//! Depth is reversed (research 3 section 3c): with `Depth32Float`, a far
//! plane at 1e5 and the near plane at 0.01, two surfaces 0.002 apart at
//! 10,000 units resolve, against 4,096 units for standard depth. It needs no
//! feature, only the projection, a `Greater` test and a clear to 0. It must
//! name a 32-bit float format: `Depth24Plus` is 24-bit unorm on DX12 and
//! loses the gain (finding 13).

use super::device::Gpu;
use super::texture::GpuTexture;

/// Depth with stencil, 32-bit float (not `Depth24Plus`, finding 13).
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32FloatStencil8;
/// Depth is reversed: cleared to 0, nearer is greater.
pub const DEPTH_CLEAR: f32 = 0.0;
pub const DEPTH_COMPARE: wgpu::CompareFunction = wgpu::CompareFunction::GreaterEqual;
/// The scene's HDR colour.
pub const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The tone-mapped picture, sRGB-encoded by the last pass's shader.
pub const LDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// [`DEPTH_FORMAT`] where the device has `DEPTH32FLOAT_STENCIL8` (always on
/// DX12 and Metal), else `Depth32Float` without stencil.
pub fn depth_format(gpu: &Gpu) -> wgpu::TextureFormat {
    if gpu.has(wgpu::Features::DEPTH32FLOAT_STENCIL8) { DEPTH_FORMAT } else { wgpu::TextureFormat::Depth32Float }
}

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

impl SceneTargets {
    /// Targets of `size` (each side at least 1, at most the device's limit).
    /// All three can be sampled and copied out (read-back, snapshots); the
    /// LDR target can also be viewed as `Rgba8UnormSrgb`.
    pub fn new(gpu: &Gpu, size: [u32; 2]) -> Self {
        let limit = gpu.limits.max_texture_dimension_2d;
        let size = size.map(|side| side.clamp(1, limit));
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        let hdr = target(gpu, "scene hdr", size, HDR_FORMAT, usage | wgpu::TextureUsages::COPY_DST, &[]);
        let depth = target(gpu, "scene depth", size, depth_format(gpu), usage, &[]);
        let ldr = target(gpu, "scene ldr", size, LDR_FORMAT, usage | wgpu::TextureUsages::COPY_DST, &[
            wgpu::TextureFormat::Rgba8UnormSrgb,
        ]);
        Self { size, hdr, depth, ldr }
    }

    /// Bytes the three targets take.
    pub fn bytes(&self) -> u64 {
        u64::from(self.size[0]) * u64::from(self.size[1]) * (8 + 8 + 4)
    }
}

fn target(
    gpu: &Gpu,
    label: &str,
    size: [u32; 2],
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
    view_formats: &[wgpu::TextureFormat],
) -> GpuTexture {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats,
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    GpuTexture { texture, view, format, size: [size[0], size[1], 1], mips: 1 }
}

/// Targets kept by size; three sizes, as the GL preview keeps. The least
/// recently used size goes when a fourth is asked for.
#[derive(Default)]
pub struct TargetPool {
    /// Each entry with the tick it was last asked for.
    entries: Vec<(SceneTargets, u64)>,
    tick: u64,
}

impl TargetPool {
    /// Sizes kept.
    pub const KEEP: usize = 3;

    /// Targets of `size`, made on first use.
    pub fn get(&mut self, gpu: &Gpu, size: [u32; 2]) -> &SceneTargets {
        self.tick += 1;
        let limit = gpu.limits.max_texture_dimension_2d;
        let size = size.map(|side| side.clamp(1, limit));
        let at = match self.entries.iter().position(|(targets, _)| targets.size == size) {
            Some(at) => at,
            None => {
                if self.entries.len() >= Self::KEEP
                    && let Some(oldest) = self.entries.iter().enumerate().min_by_key(|(_, (_, tick))| *tick).map(|(i, _)| i)
                {
                    self.entries.swap_remove(oldest);
                }
                self.entries.push((SceneTargets::new(gpu, size), 0));
                self.entries.len() - 1
            }
        };
        let entry = &mut self.entries[at];
        entry.1 = self.tick;
        &entry.0
    }

    /// Sizes held.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether none is held.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether targets of `size` are held.
    pub fn holds(&self, size: [u32; 2]) -> bool {
        self.entries.iter().any(|(targets, _)| targets.size == size)
    }
}
