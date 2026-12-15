//! The device: windowless for tests, or the host's (the app's, from egui)
//! when hosted. Owned by B-1.
//!
//! Adapter selection asks wgpu for the high-performance adapter with no
//! surface (`request_adapter` ranks discrete, integrated, other, virtual, CPU;
//! research 3 section 6). The device gets [`Gpu::WANTED`] as far as the
//! adapter has it and the adapter's own limits, which lifts the WebGPU
//! defaults the renderer outgrows (16 sampled textures a stage, 128 MiB
//! storage bindings; finding 9).

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Waker};


#[cfg(test)]
use super::errors::GpuError;

/// Whether a device with `features` on `adapter` lets Rgba16Unorm be a
/// render attachment that is also sampled with filtering (a frame target
/// the next pass reads bilinearly). The device validates against the
/// adapter's own format features only with
/// `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`, else against the format's
/// guaranteed ones (which, with `TEXTURE_FORMAT_16BIT_NORM` alone, leave out
/// the attachment: Apple M5 on Metal).
pub fn unorm16_renderable(adapter: &wgpu::Adapter, features: wgpu::Features) -> bool {
    if !features.contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM) {
        return false;
    }
    let format = if features.contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES) {
        adapter.get_texture_format_features(wgpu::TextureFormat::Rgba16Unorm)
    } else {
        wgpu::TextureFormat::Rgba16Unorm.guaranteed_format_features(features)
    };
    format.allowed_usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING)
        && format.flags.contains(wgpu::TextureFormatFeatureFlags::FILTERABLE)
}

/// Set by [`Gpu::from_parts`]: see [`Gpu::unorm16_targets`].
static UNORM16_TARGETS: AtomicBool = AtomicBool::new(false);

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
    #[cfg(test)]
    pub fn windowless() -> Result<Gpu, GpuError> {
        // CI skips the GPU tests (`BABOON_SKIP_GPU_TESTS`): its runners have
        // a software or virtual adapter at best, so they take the no-adapter
        // path Linux's runner already takes.
        #[cfg(test)]
        if gpu_tests_skipped() {
            return Err(GpuError::NoAdapter);
        }
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            // Keep the adapter's real limits: the device asks for them all.
            apply_limit_buckets: false,
        }))
        .map_err(|_| GpuError::NoAdapter)?;
        let mut descriptor = Self::device_descriptor(&adapter);
        // `BABOON_GPU_LIMITS=gtx860m-vulkan`: the device asks for no more
        // than that adapter's limits, so wgpu refuses here what it refuses
        // there (issue 18).
        if std::env::var("BABOON_GPU_LIMITS").is_ok_and(|v| v == "gtx860m-vulkan") {
            descriptor.required_limits = gtx_860m_vulkan_limits(&descriptor.required_limits);
        }
        let (device, queue) =
            block_on(adapter.request_device(&descriptor)).map_err(|error| GpuError::Device(error.to_string()))?;
        Ok(Self::from_parts(device, queue, &adapter))
    }

    /// The host's device, queue and adapter, when the host made them (the
    /// app's, from egui's render state). Made from [`Self::device_descriptor`]
    /// (B-4 passes it in `wgpu_options`), so the features read back here are
    /// what was granted.
    pub fn from_host(device: wgpu::Device, queue: wgpu::Queue, adapter: &wgpu::Adapter) -> Gpu {
        Self::from_parts(device, queue, adapter)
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

    fn from_parts(device: wgpu::Device, queue: wgpu::Queue, adapter: &wgpu::Adapter) -> Gpu {
        let info = adapter.get_info();
        let features = device.features();
        UNORM16_TARGETS.store(unorm16_renderable(adapter, features), Ordering::Relaxed);
        let limits = device.limits();
        Gpu { device: Arc::new(device), queue: Arc::new(queue), info, features, limits }
    }

    /// Whether the last device made has `TEXTURE_FORMAT_16BIT_NORM`
    /// (requested through [`Self::WANTED`] where the adapter has it) and its
    /// adapter lets Rgba16Unorm be drawn into, sampled and filtered
    /// ([`unorm16_renderable`]: Apple M5 on Metal grants the feature but
    /// not the attachment), so level loads can describe UNORM16 frame
    /// targets before they hold a `Gpu`. False until a device exists.
    pub fn unorm16_targets() -> bool {
        UNORM16_TARGETS.load(Ordering::Relaxed)
    }

    /// Whether the device has every feature in `features`.
    pub fn has(&self, features: wgpu::Features) -> bool {
        self.features.contains(features)
    }

    /// The adapter as a file-name-safe key: its name and backend
    /// (`apple-m2-max-metal`). Goldens are kept per adapter under this name.
    #[cfg(test)]
    pub fn adapter_key(&self) -> String {
        adapter_key(&self.info.name, self.info.backend)
    }

    /// Block until the GPU has finished all submitted work.
    #[cfg(test)]
    pub fn wait_idle(&self) {
        let _ = self
            .device
            .poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(30)) });
    }
}

/// `limits` no better than an NVIDIA GeForce GTX 860M's (Maxwell) on Vulkan
/// as wgpu-hal reports them (`vulkan/adapter.rs` `to_wgpu_limits`): the
/// device limits a user's Windows machine had (issue 18). Above all
/// `maxUniformBufferRange`, 64 KiB on every NVIDIA Vulkan driver, where
/// Metal reports its largest buffer.
#[cfg(test)]
pub fn gtx_860m_vulkan_limits(limits: &wgpu::Limits) -> wgpu::Limits {
    wgpu::Limits {
        max_texture_dimension_1d: limits.max_texture_dimension_1d.min(16384),
        max_texture_dimension_2d: limits.max_texture_dimension_2d.min(16384),
        max_texture_array_layers: limits.max_texture_array_layers.min(2048),
        max_uniform_buffer_binding_size: limits.max_uniform_buffer_binding_size.min(64 << 10),
        max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size.min(i32::MAX as u64),
        max_dynamic_uniform_buffers_per_pipeline_layout: limits.max_dynamic_uniform_buffers_per_pipeline_layout.min(15),
        max_dynamic_storage_buffers_per_pipeline_layout: limits.max_dynamic_storage_buffers_per_pipeline_layout.min(16),
        max_vertex_buffers: limits.max_vertex_buffers.min(32),
        max_vertex_attributes: limits.max_vertex_attributes.min(32),
        max_inter_stage_shader_variables: limits.max_inter_stage_shader_variables.min(31),
        max_color_attachments: limits.max_color_attachments.min(8),
        min_uniform_buffer_offset_alignment: limits.min_uniform_buffer_offset_alignment.max(256),
        min_storage_buffer_offset_alignment: limits.min_storage_buffer_offset_alignment.max(32),
        ..*limits
    }
}

/// [`Gpu::adapter_key`] from an adapter's name and backend.
#[cfg(test)]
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

/// Whether the tests are told to run without a GPU (`BABOON_SKIP_GPU_TESTS`,
/// set by CI).
#[cfg(test)]
pub(crate) fn gpu_tests_skipped() -> bool {
    std::env::var_os("BABOON_SKIP_GPU_TESTS").is_some_and(|value| !value.is_empty())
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
