//! Reading a texture back to the CPU, for shots and gates. Owned by B-1.

use super::device::Gpu;
use super::texture::GpuTexture;

/// An RGBA8 texture's pixels, rows unpadded.
pub fn read_back_rgba8(gpu: &Gpu, tex: &GpuTexture) -> Vec<u8> {
    let _ = (gpu, tex);
    todo!("B-1")
}

/// An `Rgba16Float` texture's pixels as half bits, rows unpadded.
pub fn read_back_rgba16f(gpu: &Gpu, tex: &GpuTexture) -> Vec<u16> {
    let _ = (gpu, tex);
    todo!("B-1")
}
