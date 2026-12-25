//! The HUD's paint callback: one view's scene drawn inside egui's own render
//! pass by the host's [`ViewportResources`], the renderer and caches every
//! preview shares.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use blam_render::interface::chud::chud_draw::HudScene;
use blam_render::interface::chud::chud_rasterizer::{HudFrame, Pixels};
use blam_render::render::views::render_view::ViewportResources;
use eframe::egui;
use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::epaint::PaintCallbackInfo;

use crate::app::model_preview::next::host::state::{GpuOwner, host};

/// A pane's GPU view is distinct from other panes of the same HUD owner,
/// including when it moves between native windows.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ViewKey {
    owner: u64,
    viewport: egui::ViewportId,
    pane: egui::Id,
}

struct ViewSubmission {
    id: u64,
    pass: u64,
}

static NEXT_VIEW: AtomicU64 = AtomicU64::new(1);

/// Only GPU lifetimes live here, on the installed renderer's host. Hiding
/// a pane lets go of its view's buffers: the pipelines and textures it drew
/// with stay its owner's until the tab closes, so it comes back whole on its
/// first frame. Hiding a pane or replacing the device leaves the HUD's CPU
/// state with its tab.
#[derive(Default)]
pub(in crate::app::model_preview) struct HudViews {
    views: HashMap<ViewKey, ViewSubmission>,
    retired: Vec<u64>,
    drawing_root: bool,
}

impl HudViews {
    fn submit(&mut self, key: ViewKey, pass: u64) -> u64 {
        let view = self.views.entry(key).or_insert_with(|| ViewSubmission {
            id: NEXT_VIEW.fetch_add(1, Ordering::Relaxed),
            pass,
        });
        view.pass = pass;
        view.id
    }

    /// Run in app logic, before any painter holds the renderer lock.
    pub(in crate::app::model_preview) fn take_retired(
        &mut self,
        windows: &egui::ViewportIdMap<egui::ViewportInfo>,
        dropped_owners: &[u64],
    ) -> Vec<u64> {
        let mut retired = std::mem::take(&mut self.retired);
        self.views.retain(|key, view| {
            if dropped_owners.contains(&key.owner) {
                // The owner queue releases all of its views together.
                return false;
            }
            // A hidden/minimized app can run logic with no UI pass. Use
            // its window state only then: a full pass may deliberately
            // paint a hidden window (e.g. a screenshot).
            if !self.drawing_root && windows.get(&key.viewport).is_none_or(|info| info.visible() == Some(false)) {
                retired.push(view.id);
                return false;
            }
            true
        });
        retired
    }
}

/// Baboon draws all of its immediate windows inside the root UI pass.
/// Sweep there once, after the windows have been visited, not after each
/// child pass. No window's local frame count controls another's resources.
pub(in crate::app::model_preview) struct HudViewLifecycle;

impl egui::Plugin for HudViewLifecycle {
    fn debug_name(&self) -> &'static str {
        "baboon_hud_views"
    }

    fn on_begin_pass(&mut self, ui: &mut egui::Ui) {
        if ui.ctx().viewport_id() == egui::ViewportId::ROOT
            && let Some(host) = host(ui.ctx())
        {
            host.hud_views.lock().drawing_root = true;
        }
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        if ctx.viewport_id() != egui::ViewportId::ROOT {
            return;
        }
        let Some(host) = host(ctx) else { return };
        let pass = crate::app::ui_kit::frame_pass(ctx);
        let discarded = ctx.will_discard();
        let queued = {
            let mut views = host.hud_views.lock();
            views.drawing_root = false;
            let HudViews { views, retired, .. } = &mut *views;
            if !discarded {
                views.retain(|_, view| {
                    if view.pass == pass {
                        return true;
                    }
                    retired.push(view.id);
                    false
                });
            }
            !retired.is_empty()
        };
        // Retire at the next logic tick, when no painter holds the renderer
        // lock. If a HUD moved from a child to the root, the root callback
        // has drawn by then, and shares the child's bind groups. Wake even if
        // no HUD remains.
        if queued {
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }
}

#[cfg(test)]
type HudCallbackKeys = Vec<(std::sync::Weak<dyn std::any::Any + Send + Sync>, (u64, u64))>;

#[cfg(test)]
fn callback_keys_id() -> egui::Id {
    egui::Id::unique("baboon_hud_callback_keys")
}

/// The exact engine `(view, frame)` key carried by this HUD paint callback.
/// The tessellated primitive shares the allocation with the original
/// callback, and this lookup does not keep it or its scene alive.
#[cfg(test)]
pub(in crate::app) fn hud_callback_key(ctx: &egui::Context, callback: &egui::PaintCallback) -> Option<(u64, u64)> {
    let callback = Arc::downgrade(&callback.callback);
    ctx.data(|data| {
        data.get_temp::<HudCallbackKeys>(callback_keys_id())?
            .into_iter()
            .find_map(|(known, key)| known.ptr_eq(&callback).then_some(key))
    })
}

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
    /// Baboon's root UI pass, for the engine's per-view report.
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
                clip: pixels(self.clip, per_point),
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
    pane: egui::Id,
    scene: Arc<HudScene>,
    whole: egui::Rect,
    clip: egui::Rect,
) -> Option<egui::PaintCallback> {
    let clip = clip.intersect(whole);
    if !clip.is_positive() {
        return None;
    }
    let host = host(ctx)?;
    let owner = owner.token(ctx)?;
    let frame = crate::app::ui_kit::frame_pass(ctx);
    let key = ViewKey { owner, viewport: ctx.viewport_id(), pane };
    let view = host.hud_views.lock().submit(key, frame);
    let callback = HudCallback { view, scene, format: host.target_format, owner, whole, clip, frame };
    let callback = egui_wgpu::Callback::new_paint_callback(whole, callback);
    #[cfg(test)]
    ctx.data_mut(|data| {
        let keys = data.get_temp_mut_or_default::<HudCallbackKeys>(callback_keys_id());
        keys.retain(|(known, _)| known.strong_count() > 0);
        keys.push((Arc::downgrade(&callback.callback), (view, frame)));
    });
    Some(callback)
}

/// `rect` in pixels, rounded as egui rounds its viewports.
fn pixels(rect: egui::Rect, per_point: f32) -> Pixels {
    let left = (rect.min.x * per_point).round();
    let top = (rect.min.y * per_point).round();
    let right = (rect.max.x * per_point).round();
    let bottom = (rect.max.y * per_point).round();
    [left, top, right - left, bottom - top]
}
