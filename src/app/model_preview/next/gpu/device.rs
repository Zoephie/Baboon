//! The device: windowless for tests, or egui's when hosted. Owned by B-1.
//!
//! Adapter selection asks wgpu for the high-performance adapter with no
//! surface (`request_adapter` ranks discrete, integrated, other, virtual, CPU;
//! research 3 section 6). The device gets [`Gpu::WANTED`] as far as the
//! adapter has it and the adapter's own limits, which lifts the WebGPU
//! defaults the renderer outgrows (16 sampled textures a stage, 128 MiB
//! storage bindings; finding 9).

use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use eframe::egui_wgpu;

use super::errors::GpuError;

/// A wgpu device and queue with what the adapter gave.
#[derive(Clone)]
pub struct Gpu {
    pub device: Arc<wgpu::Device>,
    pub queue: Arc<wgpu::Queue>,
    pub info: wgpu::AdapterInfo,
    pub features: wgpu::Features,
    pub limits: wgpu::Limits,
}

impl Gpu {
    /// The features the renderer asks for, where the adapter has them.
    ///
    /// Beyond the design's list: `ADDRESS_MODE_CLAMP_TO_BORDER` (the bitmap
    /// address modes include border, [`super::sampler`]) and
    /// `TEXTURE_COMPRESSION_BC_SLICED_3D` (block-compressed volumes upload
    /// natively where the adapter has it, [`super::texture`]).
    pub const WANTED: wgpu::Features = wgpu::Features::TEXTURE_COMPRESSION_BC
        .union(wgpu::Features::POLYGON_MODE_LINE)
        .union(wgpu::Features::DEPTH32FLOAT_STENCIL8)
        .union(wgpu::Features::RG11B10UFLOAT_RENDERABLE)
        .union(wgpu::Features::FLOAT32_FILTERABLE)
        .union(wgpu::Features::TIMESTAMP_QUERY)
        .union(wgpu::Features::DEPTH_CLIP_CONTROL)
        .union(wgpu::Features::INDIRECT_FIRST_INSTANCE)
        .union(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM)
        .union(wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER)
        .union(wgpu::Features::TEXTURE_COMPRESSION_BC_SLICED_3D);

    /// A device with no surface (`compatible_surface: None`), for tests and
    /// snapshots. Reads no environment (`new_without_display_handle`), so the
    /// adapter a test gets doesn't depend on `WGPU_BACKEND`.
    pub fn windowless() -> Result<Gpu, GpuError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            // Keep the adapter's real limits: the device asks for them all.
            apply_limit_buckets: false,
        }))
        .map_err(|_| GpuError::NoAdapter)?;
        let (device, queue) = block_on(adapter.request_device(&Self::device_descriptor(&adapter)))
            .map_err(|error| GpuError::Device(error.to_string()))?;
        Ok(Self::from_parts(device, queue, adapter.get_info()))
    }

    /// egui's device, when the app runs on wgpu. egui made it from
    /// [`Self::device_descriptor`] (B-4 passes it in `wgpu_options`), so the
    /// features read back here are what was granted.
    pub fn from_render_state(rs: &egui_wgpu::RenderState) -> Gpu {
        Self::from_parts(rs.device.clone(), rs.queue.clone(), rs.adapter.get_info())
    }

    /// [`Self::WANTED`] as far as `adapter` has it, with the adapter's limits.
    pub fn device_descriptor(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> {
        wgpu::DeviceDescriptor {
            label: Some("scenario preview"),
            required_features: Self::WANTED & adapter.features(),
            required_limits: adapter.limits(),
            experimental_features: wgpu::ExperimentalFeatures::default(),
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
        }
    }

    fn from_parts(device: wgpu::Device, queue: wgpu::Queue, info: wgpu::AdapterInfo) -> Gpu {
        let features = device.features();
        let limits = device.limits();
        Gpu { device: Arc::new(device), queue: Arc::new(queue), info, features, limits }
    }

    /// Whether the device has every feature in `features`.
    pub fn has(&self, features: wgpu::Features) -> bool {
        self.features.contains(features)
    }

    /// The adapter as a file-name-safe key: its name and backend
    /// (`apple-m2-max-metal`). Goldens are kept per adapter under this name.
    pub fn adapter_key(&self) -> String {
        adapter_key(&self.info.name, self.info.backend)
    }

    /// Block until the GPU has finished all submitted work.
    pub fn wait_idle(&self) {
        let _ = self
            .device
            .poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(30)) });
    }
}

/// [`Gpu::adapter_key`] from an adapter's name and backend.
pub fn adapter_key(name: &str, backend: wgpu::Backend) -> String {
    let backend = format!("{backend:?}").to_ascii_lowercase();
    let mut key = String::with_capacity(name.len() + backend.len() + 1);
    let mut dash = false;
    for c in name.chars().chain(std::iter::once(' ')).chain(backend.chars()) {
        if c.is_ascii_alphanumeric() {
            key.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash && !key.is_empty() {
            key.push('-');
            dash = true;
        }
    }
    key.trim_end_matches('-').to_owned()
}

/// Run a wgpu future to completion on this thread. On native back ends
/// wgpu's futures (adapter and device requests, error-scope pops) are ready
/// when first polled; this keeps polling without an executor dependency.
pub(crate) fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
            return value;
        }
        std::thread::yield_now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The key keeps letters and digits, lower-cased, with single dashes.
    #[test]
    fn an_adapter_key_is_file_name_safe() {
        assert_eq!(adapter_key("Apple M2 Max (GPU)", wgpu::Backend::Metal), "apple-m2-max-gpu-metal");
        assert_eq!(adapter_key("  Microsoft Basic Render Driver", wgpu::Backend::Dx12), "microsoft-basic-render-driver-dx12");
    }
}
