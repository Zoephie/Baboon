//! Hosting in egui: the renderer installed from egui's wgpu render state,
//! the scenario panel that replaces the GL preview's under wgpu, and its
//! viewport (route A: a paint callback rendering into the renderer's own
//! targets). Owned by B-4.
//!
//! Every other previewable tag keeps the GL preview's panel under wgpu, its
//! picture drawn by [`object_view`] through the per-game object frames
//! (`blam_render::render::views::render_object_view_draws`) in place of the GL paint callback (SW-1).

#[cfg(all(test, any(target_os = "macos", windows)))]
mod device_lost;
pub mod egui;
pub mod gizmo;
pub mod input;
pub mod layers;
#[cfg(all(test, any(target_os = "macos", windows)))]
mod object_gate;
#[cfg(test)]
mod object_draws;
pub mod object_view;
pub mod panel;
pub mod present;
pub mod readouts;
pub mod sidebar;
pub mod snapshot;
pub mod state;
pub mod toolbar;
#[cfg(test)]
mod view_menu_gate;
pub mod viewport;

pub use panel::draw_panel;
pub use state::{active, device_loss_simulation_offered, install, simulate_device_loss, sync_render_state};
