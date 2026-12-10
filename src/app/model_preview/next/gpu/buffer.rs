//! The per-frame uniform ring: one buffer, one `write_buffer` a frame,
//! 256-byte aligned dynamic offsets (finding 18). Owned by B-1.

use super::device::Gpu;

/// The frame's uniforms. Fields: B-1.
#[derive(Default)]
pub struct FrameUniforms {}

impl FrameUniforms {
    /// Append `bytes`; their dynamic offset.
    pub fn push(&mut self, bytes: &[u8]) -> u32 {
        let _ = bytes;
        todo!("B-1")
    }

    /// Write the frame's uniforms to the GPU.
    pub fn flush(&mut self, gpu: &Gpu) {
        let _ = gpu;
        todo!("B-1")
    }
}
