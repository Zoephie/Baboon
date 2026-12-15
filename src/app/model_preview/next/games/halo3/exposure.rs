//! Reading Halo 3's exposure surface back (`camera_fx::exposure_stage`,
//! drawn into [`EXPOSURE_TARGET_NAME`]) for the meter
//! (`camera_fx::ExposureMeter`, `Halo3LevelState::meter_exposure` /
//! `settle_exposure`).
//!
//! The game locks the surface drawn three frames before
//! (`c_exposure::get_next_exposure_surface`), so its read never waits on the
//! frame in flight. A live view does the same here ([`ExposureReadback`]):
//! each frame copies its surface into a small buffer, mapped once the copy
//! is submitted (`CommandEncoder::map_buffer_on_submit`: never while another
//! view's frame is still being recorded on the same encoder), and hands the
//! meter whatever has arrived. Each view keeps its own (the host keeps it
//! with the view's targets): one view's surface never meters another's
//! level. A still view reads at once ([`read_exposure`]), as often as
//! settling needs.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use super::level_frame::EXPOSURE_TARGET_NAME;
use crate::app::model_preview::next::cache::ResourceCaches;
use crate::app::model_preview::next::gpu::readback::half_to_f32;
#[cfg(test)]
use crate::app::model_preview::next::gpu::readback::read_back_rgba16f;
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
#[cfg(test)]
pub fn read_exposure(gpu: &Gpu, caches: &mut ResourceCaches, frame: &FrameDesc, size: [u32; 2]) -> Option<f32> {
    let texture = exposure_texture(gpu, caches, frame, size)?;
    let halves = read_back_rgba16f(gpu, &texture);
    halves.first().map(|&h| half_to_f32(h)).filter(|v| v.is_finite())
}

/// A buffer's state: waiting for its copy's submission and map, mapped,
/// failed.
const MAPPING: u8 = 1;
const MAPPED: u8 = 2;
const FAILED: u8 = 3;

/// Collects a copy may wait for its map before it is given up (its encoder
/// was dropped unsubmitted, so its map never comes).
const MAX_WAIT: u32 = 240;

/// One frame's copy of the surface.
struct Slot {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    /// Collects it has waited through.
    waited: u32,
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
    /// first. Nothing is mapped here: each copy maps itself once submitted
    /// ([`Self::copy`]).
    pub fn collect(&mut self, gpu: &Gpu) -> Vec<f32> {
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        let mut out = Vec::new();
        while let Some(slot) = self.slots.front_mut() {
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
                _ if slot.waited >= MAX_WAIT => {
                    // Never submitted: dropped, not reused.
                    self.slots.pop_front();
                }
                _ => {
                    slot.waited += 1;
                    break;
                }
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
        // Mapped when the encoder's commands are submitted, not before.
        let state = Arc::new(AtomicU8::new(MAPPING));
        let mapped = Arc::clone(&state);
        encoder.map_buffer_on_submit(&buffer, wgpu::MapMode::Read, .., move |result| {
            mapped.store(if result.is_ok() { MAPPED } else { FAILED }, Ordering::Release);
        });
        self.slots.push_back(Slot { buffer, state, waited: 0 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::gpu::with_error_scope;
    use crate::app::model_preview::next::harness::device;

    /// A 1×1 exposure surface holding the half `bits` in its red.
    fn surface(gpu: &Gpu, bits: u16) -> GpuTexture {
        let format = wgpu::TextureFormat::Rgba16Float;
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("exposure test surface"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let half = bits.to_le_bytes();
        let texel = [half[0], half[1], 0, 0, 0, 0, 0, 0];
        gpu.queue.write_texture(texture.as_image_copy(), &texel, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(8), rows_per_image: None }, wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        GpuTexture { texture, view, format, size: [1, 1, 1], mips: 1 }
    }

    /// Two Halo 3 views on one encoder, as egui records both before one
    /// submit: each collects and copies between the other's copy and the
    /// submit. Every submit is clean (no copy is mapped before it is
    /// submitted), and each view's meter gets its own surface's values
    /// (view A's 1.5, view B's -2), never the other's. The control: one
    /// read-back shared by both views gets both surfaces' values, the mix a
    /// view's meter must not see.
    #[test]
    fn two_views_read_their_own_surfaces_and_never_submit_a_mapped_copy() {
        let Some(gpu) = device::gpu_for("exposure read-back, two views") else { return };
        // 1.5 and -2 as halves.
        let (a, b) = (surface(gpu, 0x3E00), surface(gpu, 0xC000));
        assert_eq!((half_to_f32(0x3E00), half_to_f32(0xC000)), (1.5, -2.0));
        let (mut readback_a, mut readback_b, mut shared) = (ExposureReadback::default(), ExposureReadback::default(), ExposureReadback::default());
        let (mut seen_a, mut seen_b, mut seen_shared) = (Vec::new(), Vec::new(), Vec::new());
        for frame in 0..40 {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("exposure two views") });
            let submitted = with_error_scope(gpu, || {
                seen_a.extend(readback_a.collect(gpu));
                readback_a.copy(gpu, &mut encoder, &a);
                seen_b.extend(readback_b.collect(gpu));
                readback_b.copy(gpu, &mut encoder, &b);
                seen_shared.extend(shared.collect(gpu));
                shared.copy(gpu, &mut encoder, &a);
                seen_shared.extend(shared.collect(gpu));
                shared.copy(gpu, &mut encoder, &b);
                gpu.queue.submit([encoder.finish()]);
            });
            assert!(submitted.is_ok(), "frame {frame}: {submitted:?}");
            if seen_a.len() >= 3 && seen_b.len() >= 3 {
                break;
            }
            let _ = gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(5)) });
        }
        assert!(seen_a.len() >= 3 && seen_b.len() >= 3, "both views read back: {seen_a:?} {seen_b:?}");
        assert!(seen_a.iter().all(|&v| v == 1.5), "view A meters its own surface: {seen_a:?}");
        assert!(seen_b.iter().all(|&v| v == -2.0), "view B meters its own surface: {seen_b:?}");
        assert!(seen_shared.contains(&1.5) && seen_shared.contains(&-2.0), "control: a shared read-back mixes the views: {seen_shared:?}");
    }
}
