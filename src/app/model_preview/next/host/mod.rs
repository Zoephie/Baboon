//! The previews inside egui.
//!
//! - [`state`]: the one renderer on egui's device, which panes and tabs draw
//!   with it, and what happens when the device is lost.
//! - [`view`]: the views of a tab: from a world and a camera to the picture in
//!   a pane. The only file that adds a paint callback.
//! - [`clock`]: a tab's time, which its picture and its sound share.
//! - [`present`]: what stands where there is no picture (yet).
//! - The page of a scenario: [`level_tab`] is what it keeps, [`level_load`]
//!   how a level gets in, [`panel`] the page itself, with [`viewport`],
//!   [`toolbar`], [`sidebar`], [`layers`], [`readouts`], [`gizmo`] and
//!   [`input`].

pub mod clock;
#[cfg(all(test, any(target_os = "macos", windows)))]
mod device_lost;
pub mod gizmo;
pub mod input;
pub mod layers;
pub mod level_load;
pub mod level_tab;
pub mod panel;
pub mod present;
pub mod readouts;
pub mod sidebar;
pub mod state;
pub mod toolbar;
pub mod view;
pub mod viewport;

pub(in crate::app) use panel::draw_panel;
pub(in crate::app) use state::{active, device_loss_simulation_offered, install, simulate_device_loss, sync_render_state};
