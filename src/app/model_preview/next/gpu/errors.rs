//! Errors, and validation caught in an error scope: inside winit a
//! validation error aborts the process (finding 20). Owned by B-1.

use super::device::{Gpu, block_on};

/// Why no device was made.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg(test)]
pub enum GpuError {
    /// No adapter answered `request_adapter` (macOS has no software adapter;
    /// research 3 section 6).
    NoAdapter,
    /// The adapter refused the device request.
    Device(String),
}

#[cfg(test)]
impl std::fmt::Display for GpuError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoAdapter => f.write_str("no wgpu adapter"),
            Self::Device(why) => write!(f, "the adapter refused a device: {why}"),
        }
    }
}

#[cfg(test)]
impl std::error::Error for GpuError {}

/// Why a texture wasn't uploaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadError {
    /// A format or kind this device can't hold, even decoded.
    Unsupported(String),
    /// A size the device refuses, or bytes too few for the declared size.
    Size(String),
    /// wgpu refused the texture (an error scope caught it).
    Device(String),
}

impl std::fmt::Display for UploadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported(why) => write!(f, "unsupported texture: {why}"),
            Self::Size(why) => write!(f, "texture size: {why}"),
            Self::Device(why) => write!(f, "wgpu refused the texture: {why}"),
        }
    }
}

impl std::error::Error for UploadError {}

/// Run `f` in a validation error scope; the first validation error, if any.
///
/// Scopes are per thread (`Device::push_error_scope`), so this catches only
/// what `f` does on the calling thread; pipeline workers open their own.
/// Out-of-memory errors are caught too, in an outer scope, so neither reaches
/// the uncaptured handler (which aborts inside winit).
pub fn with_error_scope<T>(gpu: &Gpu, f: impl FnOnce() -> T) -> Result<T, wgpu::Error> {
    let memory = gpu.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let value = f();
    let validation = block_on(validation.pop());
    let memory = block_on(memory.pop());
    match validation.or(memory) {
        Some(error) => Err(error),
        None => Ok(value),
    }
}
