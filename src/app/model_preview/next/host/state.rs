//! The installed renderer, and per-tab state kept in egui memory by tag.
//! Owned by B-4.

use eframe::egui;
use eframe::egui_wgpu;

/// Install the renderer from egui's wgpu render state (`None` under glow).
pub fn install(ctx: &egui::Context, render_state: Option<&egui_wgpu::RenderState>) {
    let _ = (ctx, render_state);
    todo!("B-4")
}

/// Whether the renderer is installed: the app runs on wgpu.
pub fn active(ctx: &egui::Context) -> bool {
    let _ = ctx;
    todo!("B-4")
}
