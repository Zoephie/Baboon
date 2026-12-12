//! Reading Halo 3's exposure surface back (`camera_fx::exposure_stage`,
//! drawn into [`EXPOSURE_TARGET_NAME`]) for the meter
//! (`camera_fx::ExposureMeter`, `Halo3LevelState::meter_exposure` /
//! `settle_exposure`).
//!
//! The game locks the surface drawn three frames before
//! (`c_exposure::get_next_exposure_surface`), so its read never waits on the
//! frame in flight. A live view does the same here ([`ExposureReadback`]):
//! each frame copies its surface into a small buffer, maps the copies of
//! earlier frames once they are submitted, and hands the meter whatever has
//! arrived. A still view reads at once ([`read_exposure`]), as often as
//! settling needs.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use super::level_frame::EXPOSURE_TARGET_NAME;
use crate::app::model_preview::next::cache::ResourceCaches;
use crate::app::model_preview::next::gpu::readback::{half_to_f32, read_back_rgba16f};
use crate::app::model_preview::next::gpu::{Gpu, GpuTexture};
use crate::app::model_preview::next::stages::FrameDesc;

/// `frame`'s exposure surface as drawn at scene size `size` (the texture the
/// executor drew it into), or `None` for a frame without one.
pub fn exposure_texture(gpu: &Gpu, caches: &mut ResourceCaches, frame: &FrameDesc, size: [u32; 2]) -> Option<Arc<GpuTexture>> {
    let index = frame.targets.iter().position(|t| t.name == EXPOSURE_TARGET_NAME)?;
    let ordinals = frame.target_ordinals(size);
    let target = &frame.targets[index];
    Some(caches.meshes.frame.target_nth(gpu, target.format, target.size_at(size), ordinals[index]))
}

/// The exposure surface `frame` last drew (its red: the metered log2
/// intensity), read now, waiting for the GPU. For stills and tests.
pub fn read_exposure(gpu: &Gpu, caches: &mut ResourceCaches, frame: &FrameDesc, size: [u32; 2]) -> Option<f32> {
    let texture = exposure_texture(gpu, caches, frame, size)?;
    let halves = read_back_rgba16f(gpu, &texture);
    halves.first().map(|&h| half_to_f32(h)).filter(|v| v.is_finite())
}

/// A buffer's state: copied (not yet submitted), mapping, mapped, failed.
const COPIED: u8 = 0;
const MAPPING: u8 = 1;
const MAPPED: u8 = 2;
const FAILED: u8 = 3;

/// One frame's copy of the surface.
struct Slot {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
}

/// The live view's reads of the exposure surface: never waiting on the GPU.
#[derive(Default)]
pub struct ExposureReadback {
    /// Copies in flight, oldest first.
    slots: VecDeque<Slot>,
    /// Buffers read and free again.
    free: Vec<wgpu::Buffer>,
}

/// One texel's row, padded to the copy alignment.
const ROW: u64 = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64;

/// At most this many copies wait to be read (a stalled GPU skips frames).
const MAX_IN_FLIGHT: usize = 4;

impl ExposureReadback {
    /// The measurements that have arrived since the last call, oldest
    /// first, after mapping the copies already submitted (call before
    /// recording this frame's).
    pub fn collect(&mut self, gpu: &Gpu) -> Vec<f32> {
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        let mut out = Vec::new();
        while let Some(slot) = self.slots.front() {
            match slot.state.load(Ordering::Acquire) {
                MAPPED => {
                    let slot = self.slots.pop_front().expect("a front slot");
                    {
                        let mapped = slot.buffer.slice(..8).get_mapped_range();
                        if let Ok(mapped) = mapped {
                            let value = half_to_f32(u16::from_le_bytes([mapped[0], mapped[1]]));
                            if value.is_finite() {
                                out.push(value);
                            }
                        }
                    }
                    slot.buffer.unmap();
                    self.free.push(slot.buffer);
                }
                FAILED => {
                    self.slots.pop_front();
                }
                _ => break,
            }
        }
        // The copies recorded last frame are submitted by now: map them.
        for slot in &self.slots {
            if slot
                .state
                .compare_exchange(COPIED, MAPPING, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                let state = Arc::clone(&slot.state);
                slot.buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| {
                    state.store(if result.is_ok() { MAPPED } else { FAILED }, Ordering::Release);
                });
            }
        }
        out
    }

    /// Record this frame's copy of `texture` (the exposure surface) into
    /// `encoder`, unless too many are already waiting.
    pub fn copy(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, texture: &GpuTexture) {
        if self.slots.len() >= MAX_IN_FLIGHT {
            return;
        }
        let buffer = self.free.pop().unwrap_or_else(|| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("halo3 exposure read-back"),
                size: ROW,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &texture.texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(ROW as u32), rows_per_image: None } },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        self.slots.push_back(Slot { buffer, state: Arc::new(AtomicU8::new(COPIED)) });
    }
}
