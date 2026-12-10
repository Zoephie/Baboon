//! Texture uploads: BC1 to BC7 natively, odd BC sizes padded or decoded on
//! the CPU (finding 12), formats with no GPU twin decoded to RGBA8. Owned by
//! B-1.

use blam_tags::bitmap::{BitmapFormat, SubresourceOrder};

use super::device::Gpu;
use super::errors::UploadError;

/// A texture and its default view.
pub struct GpuTexture {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub format: wgpu::TextureFormat,
    /// Width, height, and depth or layers.
    pub size: [u32; 3],
    pub mips: u32,
}

/// A texture's dimensionality.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextureKind {
    D2,
    /// Layers.
    D2Array(u32),
    Cube,
    /// Depth.
    D3(u32),
}

/// A bitmap image as stored, to upload.
pub struct TextureUpload<'a> {
    pub format: BitmapFormat,
    pub kind: TextureKind,
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub srgb: bool,
    pub order: SubresourceOrder,
    pub bytes: &'a [u8],
}

/// Upload `up` as a texture.
pub fn upload_texture(gpu: &Gpu, up: &TextureUpload<'_>) -> Result<GpuTexture, UploadError> {
    let _ = (gpu, up);
    todo!("B-1")
}
