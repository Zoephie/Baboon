//! Windowless shots with pixel gates (tests only). Goldens are kept per
//! adapter under `harness/goldens/<adapter>.json`; an unknown adapter records
//! and skips. The object gates' kit pictures are `object_goldens`. Owned by B-1.

pub mod decorator_shots;
pub mod device;
pub mod gates;
pub mod object_shot;
pub mod shot;
// The object gates that use it are macOS-only (their kits and goldens).
#[cfg(target_os = "macos")]
pub mod object_goldens;
pub mod synthetic;
