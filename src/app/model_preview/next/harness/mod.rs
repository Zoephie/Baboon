//! Windowless shots with pixel gates (tests only). Goldens are kept per
//! adapter under `harness/goldens/<adapter>.json`; an unknown adapter records
//! and skips. The GL oracle (`model_preview::harness`) keeps working beside
//! it. Owned by B-1.

pub mod decorator_shots;
pub mod device;
pub mod gates;
pub mod object_shot;
pub mod shot;
pub mod synthetic;
#[cfg(any(target_os = "macos", windows))]
pub mod gl_oracle;
