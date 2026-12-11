//! Samplers, shared by state. Owned by B-1.
//!
//! A stage binds at most 16 samplers (`max_samplers_per_shader_stage` is 16
//! on Metal and the WebGPU default; finding 9), while Baboon can author 96
//! distinct states (4 address modes × 24 filter/anisotropy states,
//! `gl/texture.rs:142-173`). Textures therefore share sampler objects by
//! state: two states that make the same wgpu sampler get the same `Arc`.

use std::collections::HashMap;
use std::sync::Arc;

use super::device::Gpu;

/// A texture filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Filter {
    Point,
    Bilinear,
    Trilinear,
    Anisotropic,
}

/// A sampler's state; the cache keys it by its bits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SamplerState {
    pub address: [wgpu::AddressMode; 3],
    pub filter: Filter,
    pub anisotropy: u16,
    pub border: Option<[f32; 4]>,
}

impl SamplerState {
    /// Trilinear, wrapping on every axis: a bitmap's default.
    pub const fn wrap() -> Self {
        Self { address: [wgpu::AddressMode::Repeat; 3], filter: Filter::Trilinear, anisotropy: 1, border: None }
    }

    /// Point-sampled, clamped: for fetching render targets.
    pub const fn point_clamp() -> Self {
        Self { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Point, anisotropy: 1, border: None }
    }

    /// Bilinear, clamped: the gen3 engines' extern frame textures, among
    /// them `scene_ldr_texture` (Ares `submit_extern_texture`, H3 MCC
    /// 0x180288510).
    pub const fn bilinear_clamp() -> Self {
        Self { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None }
    }
}

/// What a sampler is made from, normalized: states that make the same wgpu
/// sampler make the same key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SamplerKey {
    address: [wgpu::AddressMode; 3],
    filter: Filter,
    anisotropy: u16,
    border: Option<wgpu::SamplerBorderColor>,
}

impl SamplerKey {
    fn new(gpu: &Gpu, state: SamplerState) -> Self {
        let border_allowed = gpu.has(wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER);
        let address = state.address.map(|mode| match mode {
            // Without the feature, border is refused; clamp to the edge is
            // the nearest the device has.
            wgpu::AddressMode::ClampToBorder if !border_allowed => wgpu::AddressMode::ClampToEdge,
            mode => mode,
        });
        let border = address
            .contains(&wgpu::AddressMode::ClampToBorder)
            .then(|| border_color(state.border.unwrap_or([0.0; 4])));
        // wgpu takes anisotropy only with every filter linear; it is 1 for
        // the others, so they share regardless of the anisotropy asked.
        let anisotropy = match state.filter {
            Filter::Anisotropic => state.anisotropy.clamp(1, 16),
            _ => 1,
        };
        Self { address, filter: state.filter, anisotropy, border }
    }

    fn descriptor(self) -> wgpu::SamplerDescriptor<'static> {
        let (mag, min, mip) = match self.filter {
            Filter::Point => (wgpu::FilterMode::Nearest, wgpu::FilterMode::Nearest, wgpu::MipmapFilterMode::Nearest),
            Filter::Bilinear => (wgpu::FilterMode::Linear, wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Nearest),
            Filter::Trilinear | Filter::Anisotropic => {
                (wgpu::FilterMode::Linear, wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Linear)
            }
        };
        wgpu::SamplerDescriptor {
            label: Some("shared sampler"),
            address_mode_u: self.address[0],
            address_mode_v: self.address[1],
            address_mode_w: self.address[2],
            mag_filter: mag,
            min_filter: min,
            mipmap_filter: mip,
            lod_min_clamp: 0.0,
            lod_max_clamp: 32.0,
            compare: None,
            anisotropy_clamp: self.anisotropy,
            border_color: self.border,
        }
    }
}

/// wgpu has four border colours, not any colour: the nearest of them.
/// Transparent when alpha is under a half, else white or black by luminance.
fn border_color(rgba: [f32; 4]) -> wgpu::SamplerBorderColor {
    if rgba[3] < 0.5 {
        wgpu::SamplerBorderColor::TransparentBlack
    } else if rgba[0] * 0.299 + rgba[1] * 0.587 + rgba[2] * 0.114 >= 0.5 {
        wgpu::SamplerBorderColor::OpaqueWhite
    } else {
        wgpu::SamplerBorderColor::OpaqueBlack
    }
}

/// Samplers by state.
#[derive(Default)]
pub struct SamplerCache {
    samplers: HashMap<SamplerKey, Arc<wgpu::Sampler>>,
}

impl SamplerCache {
    /// The sampler for `state`, made on first use.
    pub fn get(&mut self, gpu: &Gpu, state: SamplerState) -> Arc<wgpu::Sampler> {
        let key = SamplerKey::new(gpu, state);
        self.samplers
            .entry(key)
            .or_insert_with(|| Arc::new(gpu.device.create_sampler(&key.descriptor())))
            .clone()
    }

    /// Distinct samplers made so far.
    pub fn len(&self) -> usize {
        self.samplers.len()
    }

    /// Whether none has been made.
    pub fn is_empty(&self) -> bool {
        self.samplers.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Border colours go to the nearest of wgpu's four.
    #[test]
    fn border_colours_round_to_the_four_wgpu_has() {
        assert_eq!(border_color([1.0, 1.0, 1.0, 1.0]), wgpu::SamplerBorderColor::OpaqueWhite);
        assert_eq!(border_color([0.1, 0.0, 0.2, 1.0]), wgpu::SamplerBorderColor::OpaqueBlack);
        assert_eq!(border_color([1.0, 1.0, 1.0, 0.0]), wgpu::SamplerBorderColor::TransparentBlack);
    }
}
