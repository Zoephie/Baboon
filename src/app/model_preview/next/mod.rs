//! The scenario preview's new renderer, on wgpu, behind the `wgpu-preview`
//! feature (docs/scenario-preview-build.md). It lives inside `model_preview`
//! to reuse the preview's material resolve, kit helpers and translators
//! without widening them; the GL preview is not edited.
//!
//! - [`gpu`]: the wgpu toolkit: device, targets, textures, samplers, uniform
//!   ring, pipeline cache, read-back, error scopes (B-1).
//! - `harness`: windowless shots and pixel gates, tests only (B-1).
//! - [`scene`]: meshes, instances, objects, materials and constants (B-2).
//! - [`stages`]: frames described as data, and their executor (B-2).
//! - [`cache`]: texture, mesh and shader caches under one budget (B-2).
//! - [`camera`]: free and orbit cameras, the reversed-depth projection (B-2).
//! - [`host`]: hosting in egui: install, the panel and its viewport (B-4).
//! - [`level`]: a scenario's level loaded and drawn (B-4, stage 2).
//! - [`games`]: per-game passes and frames (Phase 2).

// Scaffold (P0): nothing reaches the new renderer until B-4 installs it from
// the app, so its items and the re-exports below go unused; remove this once
// `host` is wired.
#![allow(dead_code, unused_imports)]

pub mod cache;
pub mod camera;
pub mod effects;
pub mod editor;
pub mod games;
pub mod gpu;
#[cfg(test)]
pub(crate) mod harness;
pub mod host;
pub mod level;
pub mod overlay;
pub mod scene;
pub mod stages;
