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
    /// The mip levels the level of detail is clamped to, finest first:
    /// Direct3D 11's `MinLOD` and `MaxLOD` (`None`: unclamped, −FLT_MAX
    /// and FLT_MAX). A Halo 4 or H2AMP material's `bitmap max mipmap` and
    /// `bitmap min mipmap` (`h4::materials::options::h4_sampler`).
    pub lod: [Option<u8>; 2],
}

impl SamplerState {
    /// Trilinear, wrapping on every axis: a bitmap's default.
    pub const fn wrap() -> Self {
        Self { address: [wgpu::AddressMode::Repeat; 3], filter: Filter::Trilinear, anisotropy: 1, border: None, lod: [None; 2] }
    }

    /// Point-sampled, clamped: for fetching render targets.
    pub const fn point_clamp() -> Self {
        Self { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Point, anisotropy: 1, border: None, lod: [None; 2] }
    }

    /// Bilinear, clamped: the gen3 engines' extern frame textures, among
    /// them `scene_ldr_texture` (Ares `submit_extern_texture`, H3 MCC
    /// 0x180288510).
    pub const fn bilinear_clamp() -> Self {
        Self { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] }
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
    lod: [Option<u8>; 2],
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
        Self { address, filter: state.filter, anisotropy, border, lod: state.lod }
    }

    fn descriptor(self) -> wgpu::SamplerDescriptor<'static> {
        let (mag, min, mip) = match self.filter {
            Filter::Point => (wgpu::FilterMode::Nearest, wgpu::FilterMode::Nearest, wgpu::MipmapFilterMode::Nearest),
            Filter::Bilinear => (wgpu::FilterMode::Linear, wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Nearest),
            Filter::Trilinear | Filter::Anisotropic => {
                (wgpu::FilterMode::Linear, wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Linear)
            }
        };
        let (lod_min, lod_max) = lod_clamps(self.lod);
        wgpu::SamplerDescriptor {
            label: Some("shared sampler"),
            address_mode_u: self.address[0],
            address_mode_v: self.address[1],
            address_mode_w: self.address[2],
            mag_filter: mag,
            min_filter: min,
            mipmap_filter: mip,
            lod_min_clamp: lod_min,
            lod_max_clamp: lod_max,
            compare: None,
            anisotropy_clamp: self.anisotropy,
            border_color: self.border,
        }
    }
}

/// A state's `[MinLOD, MaxLOD]` as wgpu's clamps: unclamped is 0..32
/// (wgpu refuses a negative minimum, and no mip sits below level 0); a
/// maximum under the minimum is raised to it (wgpu refuses the reverse).
fn lod_clamps(lod: [Option<u8>; 2]) -> (f32, f32) {
    let min = lod[0].map_or(0.0, f32::from);
    let max = lod[1].map_or(32.0, f32::from).max(min);
    (min, max)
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
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.samplers.len()
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mip clamps: none is wgpu's full range; either end alone; a maximum
    /// under the minimum meets it.
    #[test]
    fn mip_clamps_become_wgpu_lod_clamps() {
        assert_eq!(lod_clamps([None, None]), (0.0, 32.0));
        assert_eq!(lod_clamps([None, Some(3)]), (0.0, 3.0));
        assert_eq!(lod_clamps([Some(2), None]), (2.0, 32.0));
        assert_eq!(lod_clamps([Some(4), Some(1)]), (4.0, 4.0));
    }

    /// Border colours go to the nearest of wgpu's four.
    #[test]
    fn border_colours_round_to_the_four_wgpu_has() {
        assert_eq!(border_color([1.0, 1.0, 1.0, 1.0]), wgpu::SamplerBorderColor::OpaqueWhite);
        assert_eq!(border_color([0.1, 0.0, 0.2, 1.0]), wgpu::SamplerBorderColor::OpaqueBlack);
        assert_eq!(border_color([1.0, 1.0, 1.0, 0.0]), wgpu::SamplerBorderColor::TransparentBlack);
    }
}
