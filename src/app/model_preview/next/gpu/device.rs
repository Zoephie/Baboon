//! The device: windowless for tests, or egui's when hosted. Owned by B-1.

use std::sync::Arc;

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
    pub const WANTED: wgpu::Features = wgpu::Features::TEXTURE_COMPRESSION_BC
        .union(wgpu::Features::POLYGON_MODE_LINE)
        .union(wgpu::Features::DEPTH32FLOAT_STENCIL8)
        .union(wgpu::Features::RG11B10UFLOAT_RENDERABLE)
        .union(wgpu::Features::FLOAT32_FILTERABLE)
        .union(wgpu::Features::TIMESTAMP_QUERY)
        .union(wgpu::Features::DEPTH_CLIP_CONTROL)
        .union(wgpu::Features::INDIRECT_FIRST_INSTANCE)
        .union(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM);

    /// A device with no surface (`compatible_surface: None`), for tests and
    /// snapshots.
    pub fn windowless() -> Result<Gpu, GpuError> {
        todo!("B-1")
    }

    /// egui's device, when the app runs on wgpu.
    pub fn from_render_state(rs: &egui_wgpu::RenderState) -> Gpu {
        let _ = rs;
        todo!("B-1")
    }

    /// [`Self::WANTED`] as far as `adapter` has it, with the adapter's limits.
    pub fn device_descriptor(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> {
        let _ = adapter;
        todo!("B-1")
    }
}
