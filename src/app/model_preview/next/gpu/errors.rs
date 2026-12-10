//! Errors, and validation caught in an error scope: inside winit a
//! validation error aborts the process (finding 20). Owned by B-1.

use super::device::Gpu;

/// Why no device was made. Variants: B-1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuError {
    NoAdapter,
    Device(String),
}

/// Why a texture wasn't uploaded. Variants: B-1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadError {
    Unsupported(String),
    Size(String),
}

/// Run `f` in a validation error scope; the first validation error, if any.
pub fn with_error_scope<T>(gpu: &Gpu, f: impl FnOnce() -> T) -> Result<T, wgpu::Error> {
    let _ = (gpu, f);
    todo!("B-1")
}
