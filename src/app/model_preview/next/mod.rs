//! The preview's renderer, on wgpu (docs/scenario-preview-build.md). It
//! lives inside `model_preview` to reuse the preview's material resolve, kit
//! helpers and translators without widening them.
//!
//! - The wgpu toolkit (device, targets, textures, samplers, uniform ring,
//!   pipeline cache, read-back, error scopes), the scene, the frame stages
//!   and their executor, and the caches are the engine's: `blam_render`
//!   (`rasterizer`, `render`, `cache`; its shot harness behind `test-support`).
//! - `harness`: the object and decorator shots and the object goldens, which
//!   stand on the app's loads, tests only.
//! - [`camera`]: Sapien's camera bookmarks and the object view's test orbit.
//! - [`host`]: hosting in egui: install, the panel and its viewport (B-4).
//! - [`level`]: a scenario's level loaded and drawn (B-4, stage 2).
//! - [`games`]: per-game passes and frames (Phase 2).

// Scaffold (P0): nothing reaches the new renderer until B-4 installs it from
// the app, so its items and the re-exports below go unused; remove this once
// `host` is wired.

pub mod camera;
pub mod effects;
pub mod editor;
pub mod games;
#[cfg(test)]
pub(crate) mod harness;
pub mod host;
pub mod level;
pub mod overlay;
#[cfg(test)]
mod render_kit_tests;
