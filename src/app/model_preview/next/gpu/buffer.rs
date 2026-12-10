//! The per-frame uniform ring: one buffer, one `write_buffer` a frame,
//! 256-byte aligned dynamic offsets (finding 18). Owned by B-1.
//!
//! A `Queue::write_buffer` per draw costs 1.3–1.6 µs a call, one upload of a
//! 5 MB buffer 0.47 ms (research 3 section 3h), and one bind group with a
//! dynamic offset costs the same as a bind group a draw. So a frame pushes
//! every draw's block here, flushes once, and binds the one buffer at each
//! block's offset.

use super::device::Gpu;

/// Every dynamic offset is a multiple of this. WebGPU caps
/// `min_uniform_buffer_offset_alignment` at 256, so it suits every device
/// and [`FrameUniforms::push`] needs none.
pub const UNIFORM_ALIGNMENT: u32 = 256;

/// The frame's uniforms.
#[derive(Default)]
pub struct FrameUniforms {
    /// This frame's blocks, each at a multiple of [`UNIFORM_ALIGNMENT`].
    staged: Vec<u8>,
    /// The largest block pushed since the buffer was made: the binding size.
    largest: u64,
    buffer: Option<wgpu::Buffer>,
    /// The binding size bind groups were last told, at the last flush.
    flushed_binding: u64,
    /// Bumped whenever [`Self::flush`] makes a new buffer or the binding
    /// size grows; bind groups made at an older generation must be made
    /// again.
    generation: u64,
}

impl FrameUniforms {
    /// Append `bytes`; their dynamic offset.
    pub fn push(&mut self, bytes: &[u8]) -> u32 {
        let offset = self.staged.len().next_multiple_of(UNIFORM_ALIGNMENT as usize);
        self.staged.resize(offset, 0);
        self.staged.extend_from_slice(bytes);
        self.largest = self.largest.max(bytes.len() as u64);
        u32::try_from(offset).expect("a frame's uniforms fit in 4 GiB")
    }

    /// Write the frame's uniforms to the GPU, growing the buffer when they
    /// outgrow it, and start the next frame empty.
    pub fn flush(&mut self, gpu: &Gpu) {
        if self.staged.is_empty() {
            return;
        }
        // The last block's binding may run `largest` bytes past its offset.
        let needed = (self.staged.len() as u64 + self.binding_size()).next_multiple_of(UNIFORM_ALIGNMENT as u64);
        let mut changed = self.binding_size() != self.flushed_binding;
        if self.buffer.as_ref().is_none_or(|buffer| buffer.size() < needed) {
            let size = needed.next_power_of_two().max(64 * 1024);
            self.buffer = Some(gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("frame uniforms"),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            changed = true;
        }
        if changed {
            self.flushed_binding = self.binding_size();
            self.generation += 1;
        }
        let buffer = self.buffer.as_ref().expect("made above");
        // write_buffer wants a multiple of 4 bytes.
        self.staged.resize(self.staged.len().next_multiple_of(4), 0);
        gpu.queue.write_buffer(buffer, 0, &self.staged);
        self.staged.clear();
    }

    /// The buffer the last flush wrote, to bind with dynamic offsets.
    pub fn buffer(&self) -> Option<&wgpu::Buffer> {
        self.buffer.as_ref()
    }

    /// Which buffer and binding size the last flush left: a bind group made
    /// at another generation points at a dropped buffer or binds too little.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The size to bind at each offset: the largest block pushed, rounded to
    /// 16 bytes (std140 blocks are), at least 16.
    pub fn binding_size(&self) -> u64 {
        self.largest.next_multiple_of(16).max(16)
    }

    /// Bytes pushed this frame, padding included.
    pub fn len(&self) -> usize {
        self.staged.len()
    }

    /// Whether nothing was pushed this frame.
    pub fn is_empty(&self) -> bool {
        self.staged.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Offsets are 256-byte aligned, in push order, and the binding size is
    /// the largest block.
    #[test]
    fn pushes_land_on_aligned_offsets() {
        let mut uniforms = FrameUniforms::default();
        assert_eq!(uniforms.push(&[1; 64]), 0);
        assert_eq!(uniforms.push(&[2; 300]), 256);
        assert_eq!(uniforms.push(&[3; 4]), 768);
        assert_eq!(uniforms.binding_size(), 304);
        assert_eq!(uniforms.len(), 772);
    }
}
