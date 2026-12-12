//! The installed renderer, and per-tab state kept in egui memory by tag.
//! Owned by B-4.
//!
//! [`install`] runs once, from the app's constructor, with eframe's wgpu
//! render state: `None` when the app runs on glow, which leaves the host
//! uninstalled and [`active`] false, so the GL preview draws as before. On
//! wgpu it puts the [`Host`] in egui memory and the viewport's GPU resources
//! in egui-wgpu's `CallbackResources`, where the paint callback finds them.

use std::sync::Arc;

use eframe::egui;
use eframe::egui_wgpu;

use super::egui::ViewportResources;
use crate::app::model_preview::next::gpu::Gpu;

/// The environment variable that picks the renderer at run time.
pub const RENDERER_VARIABLE: &str = "BABOON_RENDERER";

/// Whether `value` (of [`RENDERER_VARIABLE`]) leaves the app on wgpu: the
/// default, unless it asks for `glow` (the GL preview, kept one round as a
/// fallback until it is deleted).
pub fn wants_wgpu(value: Option<&str>) -> bool {
    !value.is_some_and(|value| value.trim().eq_ignore_ascii_case("glow"))
}

/// Whether this run draws on wgpu (unless [`RENDERER_VARIABLE`] is `glow`).
pub fn wgpu_requested() -> bool {
    wants_wgpu(std::env::var(RENDERER_VARIABLE).ok().as_deref())
}

/// The renderer as installed: egui's device, and the format egui's own pass
/// draws into, which the viewport's last pipeline is built for.
pub struct Host {
    pub gpu: Gpu,
    /// The window surface's format (`Bgra8Unorm`, in gamma space, on Metal),
    /// or the offscreen target's in a headless shot.
    pub target_format: wgpu::TextureFormat,
    /// Why the viewport's pipelines could not be made (a validation error
    /// caught at install), if so; the panel shows it instead of a view.
    pub failure: Option<String>,
}

fn host_id() -> egui::Id {
    egui::Id::unique("scenario-preview-next-host")
}

/// Install the renderer from egui's wgpu render state (`None` under glow).
pub fn install(ctx: &egui::Context, render_state: Option<&egui_wgpu::RenderState>) {
    let Some(render_state) = render_state else {
        return;
    };
    let resources = install_on(ctx, Gpu::from_render_state(render_state), render_state.target_format);
    render_state.renderer.write().callback_resources.insert(resources);
}

/// Install the renderer on `gpu`, its last pass drawing into
/// `target_format`: the [`Host`] into egui memory, and the viewport's GPU
/// resources returned for the caller to put in its egui-wgpu renderer's
/// `CallbackResources` (the app's from its render state, a test's from its
/// own `egui_wgpu::Renderer`).
pub fn install_on(ctx: &egui::Context, gpu: Gpu, target_format: wgpu::TextureFormat) -> ViewportResources {
    let mut resources = ViewportResources::new(&gpu, target_format);
    // Pipelines build on workers; each one landing repaints, so a level
    // shown while they build fills in as they finish (LOAD-PERF A).
    let repaint_ctx = ctx.clone();
    resources.repaint_on_pipelines(Arc::new(move || repaint_ctx.request_repaint()));
    let failure = resources.failure().map(str::to_owned);
    let host = Arc::new(Host { gpu, target_format, failure });
    ctx.data_mut(|data| data.insert_temp(host_id(), host));
    resources
}

/// Whether the renderer is installed: the app runs on wgpu.
pub fn active(ctx: &egui::Context) -> bool {
    host(ctx).is_some()
}

/// The installed renderer, if any.
pub fn host(ctx: &egui::Context) -> Option<Arc<Host>> {
    ctx.data(|data| data.get_temp::<Arc<Host>>(host_id()))
}

/// Per-tab state for the new renderer, in egui memory keyed by the tag, so
/// the GL preview's `ModelPreviewState` is untouched. `f` runs inside egui's
/// memory lock, so it must not call into the context.
pub fn with_tab_state<T, R>(ctx: &egui::Context, tag_key: &str, f: impl FnOnce(&mut T) -> R) -> R
where
    T: Clone + Default + Send + Sync + 'static,
{
    let id = egui::Id::unique(("scenario-preview-next-tab", std::any::type_name::<T>(), tag_key));
    ctx.data_mut(|data| f(data.get_temp_mut_or_default::<T>(id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_glow_selects_the_gl_preview() {
        assert!(wants_wgpu(None), "the default");
        assert!(wants_wgpu(Some("")));
        assert!(wants_wgpu(Some("wgpu")));
        assert!(wants_wgpu(Some("glow2")));
        assert!(!wants_wgpu(Some("glow")));
        assert!(!wants_wgpu(Some(" GLOW ")));
    }

    #[test]
    fn under_glow_nothing_is_installed() {
        let ctx = egui::Context::default();
        install(&ctx, None);
        assert!(!active(&ctx));
    }

    #[test]
    fn tab_state_is_kept_per_tag() {
        let ctx = egui::Context::default();
        with_tab_state::<u32, _>(&ctx, "a", |n| *n = 7);
        with_tab_state::<u32, _>(&ctx, "b", |n| *n = 9);
        assert_eq!(with_tab_state::<u32, _>(&ctx, "a", |n| *n), 7);
        assert_eq!(with_tab_state::<u32, _>(&ctx, "b", |n| *n), 9);
        assert_eq!(with_tab_state::<u32, _>(&ctx, "c", |n| *n), 0);
    }
}
