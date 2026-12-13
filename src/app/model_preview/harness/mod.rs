//! What the preview's tests stand on: finding the editing kits, and, on
//! macOS and Windows, a shot of a real model as the preview loads it. The
//! manual shot tool's variables are listed in `next::harness::object_shot`.

pub(in crate::app::model_preview) mod counters;
pub(in crate::app::model_preview) mod frame_cost;
pub(in crate::app::model_preview) mod kit;
mod wgpu_sweeps;
#[cfg(test)]
mod sampler_sweep;
#[cfg(any(target_os = "macos", windows))]
pub(in crate::app::model_preview) mod shot;
