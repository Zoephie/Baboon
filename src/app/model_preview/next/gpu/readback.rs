//! Reading a texture back to the CPU, for shots and gates. Owned by B-1.
//!
//! A copy to a mapped buffer, then a blocking poll: no `glFinish` analogue
//! is needed, and repeated frames read back the same bytes (research 3
//! section 6: 12 sequential and 12 concurrent processes, 8 threads sharing a
//! device, same hashes).

use super::device::Gpu;
#[cfg(test)]
use super::texture::GpuTexture;

/// One subresource's texels, rows unpadded: layer `layer` of mip `mip`, the
/// `aspect` of a depth-stencil format (`DepthOnly` reads `f32` depth).
/// Panics on a block-compressed format or a failed map: read-back is for
/// tests and snapshots, where either is a bug.
pub fn read_back(gpu: &Gpu, texture: &wgpu::Texture, aspect: wgpu::TextureAspect, layer: u32, mip: u32) -> Vec<u8> {
    let format = texture.format();
    let aspect_format = format.aspect_specific_format(aspect).unwrap_or(format);
    let texel = aspect_format.block_copy_size(None).expect("a format with one size per texel");
    assert_eq!(format.block_dimensions(), (1, 1), "read-back of a block-compressed texture");
    let width = (texture.width() >> mip).max(1);
    let height = (texture.height() >> mip).max(1);
    let unpadded = width * texel;
    let padded = unpadded.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("read-back"),
        size: u64::from(padded) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("read-back") });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture, mip_level: mip, origin: wgpu::Origin3d { x: 0, y: 0, z: layer }, aspect },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: None },
        },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    gpu.queue.submit([encoder.finish()]);

    let (sender, receiver) = std::sync::mpsc::channel();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    gpu.device
        .poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(30)) })
        .expect("the device finishes its work");
    receiver.recv().expect("the map callback ran").expect("the read-back buffer mapped");

    let mapped = buffer.slice(..).get_mapped_range().expect("a mapped range");
    let mut out = Vec::with_capacity(unpadded as usize * height as usize);
    for row in mapped.chunks(padded as usize) {
        out.extend_from_slice(&row[..unpadded as usize]);
    }
    drop(mapped);
    buffer.unmap();
    out
}

/// An RGBA8 texture's pixels, rows unpadded. A BGRA8 texture comes back
/// swizzled to RGBA.
#[cfg(test)]
pub fn read_back_rgba8(gpu: &Gpu, tex: &GpuTexture) -> Vec<u8> {
    use wgpu::TextureFormat as F;
    let mut bytes = read_back(gpu, &tex.texture, wgpu::TextureAspect::All, 0, 0);
    match tex.format {
        F::Rgba8Unorm | F::Rgba8UnormSrgb => {}
        F::Bgra8Unorm | F::Bgra8UnormSrgb => {
            for pixel in bytes.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }
        other => panic!("read_back_rgba8 of a {other:?} texture"),
    }
    bytes
}

/// An `Rgba16Float` texture's pixels as half bits, rows unpadded.
#[cfg(test)]
pub fn read_back_rgba16f(gpu: &Gpu, tex: &GpuTexture) -> Vec<u16> {
    assert_eq!(tex.format, wgpu::TextureFormat::Rgba16Float, "read_back_rgba16f of a {:?} texture", tex.format);
    let bytes = read_back(gpu, &tex.texture, wgpu::TextureAspect::All, 0, 0);
    bytes.as_chunks::<2>().0.iter().map(|half| u16::from_le_bytes([half[0], half[1]])).collect()
}

/// A depth texture's depth, as `f32`.
#[cfg(test)]
pub fn read_back_depth(gpu: &Gpu, tex: &GpuTexture) -> Vec<f32> {
    let bytes = read_back(gpu, &tex.texture, wgpu::TextureAspect::DepthOnly, 0, 0);
    bytes.as_chunks::<4>().0.iter().map(|v| f32::from_le_bytes([v[0], v[1], v[2], v[3]])).collect()
}

/// An `f32` from half-float bits.
pub fn half_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let mantissa = f32::from(bits & 0x3ff);
    sign * match exponent {
        0 => mantissa * 2_f32.powi(-24),
        31 if mantissa == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        _ => (1.0 + mantissa / 1024.0) * 2_f32.powi(exponent - 15),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_floats_decode() {
        assert_eq!(half_to_f32(0x3c00), 1.0);
        assert_eq!(half_to_f32(0xc000), -2.0);
        assert_eq!(half_to_f32(0x3800), 0.5);
        assert_eq!(half_to_f32(0x0001), 2_f32.powi(-24));
        assert!(half_to_f32(0x7c00).is_infinite());
    }
}
