//! Hosting in egui: the renderer installed from egui's wgpu render state,
//! the panel that replaces the GL preview's under wgpu, and its viewport
//! (route A: a paint callback rendering into the renderer's own targets).
//! Owned by B-4.

pub mod egui;
pub mod panel;
pub mod state;
pub mod viewport;

pub use panel::draw_panel;
pub use state::{active, install};
