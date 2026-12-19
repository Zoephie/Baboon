//! The HUD's paint callback: one view's scene drawn inside egui's own render
//! pass by the host's [`ViewportResources`], the renderer and caches every
//! preview shares.

use std::sync::Arc;

use blam_render::interface::chud::chud_draw::HudScene;
use blam_render::interface::chud::chud_rasterizer::{HudFrame, Pixels};
use blam_render::render::views::render_view::ViewportResources;
use eframe::egui;
use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::epaint::PaintCallbackInfo;

use crate::app::model_preview::next::host::state::{GpuOwner, host};

/// One HUD view's paint: what egui hands `prepare` and `paint`.
struct HudCallback {
    /// The view, so its buffers are its own.
    view: u64,
    scene: Arc<HudScene>,
    /// The window's format.
    format: wgpu::TextureFormat,
    /// The tab's claim on what it draws with ([`GpuOwner`]).
    owner: u64,
    /// The whole screen, in points: past the window's edges when zoomed in.
    whole: egui::Rect,
    /// The part of it in view, in points.
    clip: egui::Rect,
    /// egui's frame, for letting go of views no longer drawn.
    frame: u64,
}

impl CallbackTrait for HudCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(shared) = resources.get_mut::<ViewportResources>() {
            let per_point = screen.pixels_per_point;
            let notes = shared.prepare_hud(&HudFrame {
                view: self.view,
                scene: &self.scene,
                whole: pixels(self.whole, per_point),
                clip: pixels(self.clip.intersect(self.whole), per_point),
                target: screen.size_in_pixels,
                format: self.format,
                frame: self.frame,
                owner: Some(self.owner),
            });
            for note in notes {
                eprintln!("hud preview: {note}");
            }
        }
        Vec::new()
    }

    fn paint(&self, _info: PaintCallbackInfo, render_pass: &mut wgpu::RenderPass<'static>, resources: &CallbackResources) {
        if let Some(shared) = resources.get::<ViewportResources>() {
            shared.paint_hud(self.view, render_pass);
        }
    }
}

/// The paint callback for `scene` over `whole`, drawn where `clip` shows.
pub(super) fn hud_paint_callback(
    ctx: &egui::Context,
    owner: &GpuOwner,
    view: egui::Id,
    scene: Arc<HudScene>,
    whole: egui::Rect,
    clip: egui::Rect,
) -> Option<egui::PaintCallback> {
    let (format, owner) = (host(ctx)?.target_format, owner.token(ctx)?);
    let callback = HudCallback { view: view.value(), scene, format, owner, whole, clip, frame: ctx.cumulative_frame_nr() };
    Some(egui_wgpu::Callback::new_paint_callback(whole, callback))
}

/// `rect` in pixels, rounded as egui rounds its viewports.
fn pixels(rect: egui::Rect, per_point: f32) -> Pixels {
    let left = (rect.min.x * per_point).round();
    let top = (rect.min.y * per_point).round();
    let right = (rect.max.x * per_point).round();
    let bottom = (rect.max.y * per_point).round();
    [left, top, right - left, bottom - top]
}
