//! The installed renderer, and per-tab state kept in egui memory by tag.
//! Owned by B-4.
//!
//! [`install`] runs once, from the app's constructor, with eframe's wgpu
//! render state: `None` when the app runs on glow, which leaves the host
//! uninstalled and [`active`] false, so the GL preview draws as before. On
//! wgpu it puts the [`Host`] in egui memory and the viewport's GPU resources
//! in egui-wgpu's `CallbackResources`, where the paint callback finds them.
//!
//! Closing a tab frees all it held ([`free_closed_tabs`], run by the app
//! each frame): every slot of egui memory [`with_tab_state`] (or
//! [`note_tab_slot`]) made for it, its level, scene and load among them;
//! then, by its token ([`tab_owner`]), its views' targets and what only it
//! drew with in the shared caches (textures and their queued decodes,
//! meshes, shader stages, pipelines and their queued builds). An object
//! view's state is freed when the preview state holding its [`GpuOwner`]
//! is dropped (the GL preview's per-tab state, dropped with the tab).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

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
    /// The viewport resources' queue of closed tabs' tokens
    /// (`ViewportResources::release_queue`).
    released: Arc<Mutex<Vec<u64>>>,
    /// The app's egui-wgpu renderer, holding the viewport resources: a
    /// closed tab's GPU resources are let go of at once through it, not at
    /// the next view drawn (which, with no preview left open, never comes).
    /// Weak: the resources' repaint hook holds the context, which holds this.
    renderer: OnceLock<Weak<eframe::epaint::mutex::RwLock<egui_wgpu::Renderer>>>,
    /// Tokens of [`GpuOwner`]s dropped since the last [`free_closed_tabs`].
    dropped: Arc<Mutex<Vec<u64>>>,
}

impl Host {
    /// The adapter it draws with, as the footer and the viewport say it
    /// beside what went wrong ([`adapter_context`]).
    pub fn context(&self) -> String {
        let info = &self.gpu.info;
        adapter_context(&info.name, info.backend, info.device_type, &info.driver, &info.driver_info)
    }
}

/// An adapter in a person's words: its name, backend and kind, and its
/// driver when the backend names one (GL's `context` was the driver's own
/// description of the context it drew in).
pub fn adapter_context(name: &str, backend: wgpu::Backend, device_type: wgpu::DeviceType, driver: &str, driver_info: &str) -> String {
    let name = if name.trim().is_empty() { "an unnamed adapter" } else { name.trim() };
    let mut text = format!("{name} ({backend:?}, {device_type:?})");
    let driver: Vec<&str> = [driver, driver_info].into_iter().map(str::trim).filter(|part| !part.is_empty()).collect();
    if !driver.is_empty() {
        text.push_str(", driver ");
        text.push_str(&driver.join(" "));
    }
    text
}

fn host_id() -> egui::Id {
    egui::Id::unique("scenario-preview-next-host")
}

/// Install the renderer from egui's wgpu render state (`None` under glow).
pub fn install(ctx: &egui::Context, render_state: Option<&egui_wgpu::RenderState>) {
    let Some(render_state) = render_state else {
        return;
    };
    let mut resources = install_on(ctx, Gpu::from_render_state(render_state), render_state.target_format);
    // The app decodes textures off the UI thread (LOAD-PERF H); the
    // harnesses' `install_on` keeps decoding where a frame asks, so their
    // single frames draw whole.
    resources.decode_textures_on_workers(crate::app::model_preview::next::cache::textures::app_decoders());
    render_state.renderer.write().callback_resources.insert(resources);
    if let Some(host) = host(ctx) {
        let _ = host.renderer.set(Arc::downgrade(&render_state.renderer));
    }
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
    let released = resources.release_queue();
    let host = Arc::new(Host { gpu, target_format, failure, released, renderer: OnceLock::new(), dropped: Arc::default() });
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
    ctx.data_mut(|data| {
        note_slot::<T>(data, tag_key, id);
        f(data.get_temp_mut_or_default::<T>(id))
    })
}

/// Takes one slot of egui memory out, to be dropped outside its lock.
type Take = fn(&mut egui::util::IdTypeMap, egui::Id) -> Option<Box<dyn std::any::Any + Send + Sync>>;

fn take<T: Clone + Default + Send + Sync + 'static>(data: &mut egui::util::IdTypeMap, id: egui::Id) -> Option<Box<dyn std::any::Any + Send + Sync>> {
    data.remove_temp::<T>(id).map(|value| Box::new(value) as Box<dyn std::any::Any + Send + Sync>)
}

/// What one tab keeps: its token, and its slots of egui memory.
#[derive(Clone)]
struct TabEntry {
    owner: u64,
    slots: HashMap<egui::Id, Take>,
}

impl TabEntry {
    fn new() -> Self {
        Self { owner: new_owner(), slots: HashMap::new() }
    }
}

/// Every tab's [`TabEntry`] by tag key, and each object view's slots by
/// its [`GpuOwner`]'s token.
#[derive(Clone, Default)]
struct TabRegistry {
    tabs: HashMap<String, TabEntry>,
    objects: HashMap<u64, HashMap<egui::Id, Take>>,
}

fn registry_id() -> egui::Id {
    egui::Id::unique("scenario-preview-next-tab-registry")
}

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

/// A new token for a tab or an object view: what the shared caches note
/// as using an entry.
fn new_owner() -> u64 {
    NEXT_OWNER.fetch_add(1, Ordering::Relaxed)
}

fn tab_entry<'a>(data: &'a mut egui::util::IdTypeMap, tag_key: &str) -> &'a mut TabEntry {
    let registry = data.get_temp_mut_or_default::<TabRegistry>(registry_id());
    if !registry.tabs.contains_key(tag_key) {
        registry.tabs.insert(tag_key.to_owned(), TabEntry::new());
    }
    registry.tabs.get_mut(tag_key).expect("inserted above")
}

fn note_slot<T: Clone + Default + Send + Sync + 'static>(data: &mut egui::util::IdTypeMap, tag_key: &str, id: egui::Id) {
    tab_entry(data, tag_key).slots.entry(id).or_insert(take::<T>);
}

/// Note `id`'s slot of type `T` in egui memory as the tab `tag_key`'s, to
/// go when the tab closes: one not made by [`with_tab_state`] (a view's,
/// by its response's id).
pub fn note_tab_slot<T: Clone + Default + Send + Sync + 'static>(ctx: &egui::Context, tag_key: &str, id: egui::Id) {
    ctx.data_mut(|data| note_slot::<T>(data, tag_key, id));
}

/// The tab `tag_key`'s token: what its views' frames take from the shared
/// caches is noted under it, and let go of when the tab closes.
pub fn tab_owner(ctx: &egui::Context, tag_key: &str) -> u64 {
    ctx.data_mut(|data| tab_entry(data, tag_key).owner)
}

/// Whether the tab `tag_key` holds anything here.
pub fn holds_tab(ctx: &egui::Context, tag_key: &str) -> bool {
    ctx.data(|data| data.get_temp::<TabRegistry>(registry_id()).is_some_and(|registry| registry.tabs.contains_key(tag_key)))
}

/// Free everything the tab `tag_key` held (module doc): its slots of egui
/// memory (the level view's load is dropped with its job, which stops the
/// load at its next step), then its views and what only it used in the
/// shared caches. False when it held nothing.
pub fn free_tab(ctx: &egui::Context, tag_key: &str) -> bool {
    let taken = ctx.data_mut(|data| {
        let entry = data.get_temp_mut_or_default::<TabRegistry>(registry_id()).tabs.remove(tag_key)?;
        let values: Vec<_> = entry.slots.iter().filter_map(|(id, take)| take(data, *id)).collect();
        Some((entry.owner, values))
    });
    let Some((owner, values)) = taken else { return false };
    // Dropped outside egui's lock: a level is large, and nothing dropped
    // may call into the context while it is held.
    drop(values);
    release_gpu(ctx, owner);
    true
}

/// Free every tab here that `open` no longer has (the app's tab trees),
/// and every object view whose [`GpuOwner`] was dropped. Run by the app
/// once a frame, before it draws.
pub fn free_closed_tabs(ctx: &egui::Context, open: impl Fn(&str) -> bool) {
    let closed: Vec<String> = ctx.data(|data| {
        data.get_temp::<TabRegistry>(registry_id())
            .map(|registry| registry.tabs.keys().filter(|key| !open(key)).cloned().collect())
            .unwrap_or_default()
    });
    for key in closed {
        free_tab(ctx, &key);
    }
    let Some(host) = host(ctx) else { return };
    let dropped = std::mem::take(&mut *host.dropped.lock().unwrap_or_else(PoisonError::into_inner));
    for owner in dropped {
        let values = ctx.data_mut(|data| {
            let slots = data.get_temp_mut_or_default::<TabRegistry>(registry_id()).objects.remove(&owner).unwrap_or_default();
            slots.iter().filter_map(|(id, take)| take(data, *id)).collect::<Vec<_>>()
        });
        drop(values);
        release_gpu(ctx, owner);
    }
}

/// Queue `owner`'s GPU resources to be let go of, and let go of them at
/// once through the app's renderer (a harness's are let go
/// of at its next view drawn, or by `ViewportResources::release_queued`).
fn release_gpu(ctx: &egui::Context, owner: u64) {
    let Some(host) = host(ctx) else { return };
    host.released.lock().unwrap_or_else(PoisonError::into_inner).push(owner);
    // The app frees closed tabs in its logic pass, before any paint, so
    // egui-wgpu holds no lock on the renderer here.
    if let Some(renderer) = host.renderer.get().and_then(Weak::upgrade)
        && let Some(resources) = renderer.write().callback_resources.get_mut::<ViewportResources>()
    {
        resources.release_queued();
    }
}

/// An object view's claim on the renderer, held by the state that draws
/// it (the GL preview's `ModelPreviewState`): its token notes what the
/// view takes from the shared caches, and dropping it frees the view's
/// state and what only it used ([`free_closed_tabs`]).
pub struct GpuOwner {
    token: u64,
    /// The host's queue of dropped owners, once it drew there.
    dropped: OnceLock<Arc<Mutex<Vec<u64>>>>,
}

impl Default for GpuOwner {
    fn default() -> Self {
        Self { token: new_owner(), dropped: OnceLock::new() }
    }
}

impl GpuOwner {
    /// The token to draw with under `ctx`'s host, if it is installed.
    pub fn token(&self, ctx: &egui::Context) -> Option<u64> {
        let host = host(ctx)?;
        self.dropped.get_or_init(|| Arc::clone(&host.dropped));
        Some(self.token)
    }
}

impl Drop for GpuOwner {
    fn drop(&mut self) {
        if let Some(dropped) = self.dropped.get() {
            dropped.lock().unwrap_or_else(PoisonError::into_inner).push(self.token);
        }
    }
}

/// Note `id`'s slot of type `T` in egui memory as the object view
/// `owner`'s (a [`GpuOwner`] token), to go when its owner is dropped.
pub fn note_object_slot<T: Clone + Default + Send + Sync + 'static>(ctx: &egui::Context, owner: u64, id: egui::Id) {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<TabRegistry>(registry_id()).objects.entry(owner).or_default().entry(id).or_insert(take::<T>);
    });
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

    /// The adapter's words: its name, backend and kind, and the driver
    /// only when the backend names one (Metal names none: the control).
    #[test]
    fn the_context_names_the_adapter_and_its_backend() {
        let vulkan = adapter_context("NVIDIA GeForce RTX 4070", wgpu::Backend::Vulkan, wgpu::DeviceType::DiscreteGpu, "NVIDIA", "560.94");
        assert_eq!(vulkan, "NVIDIA GeForce RTX 4070 (Vulkan, DiscreteGpu), driver NVIDIA 560.94");
        let metal = adapter_context("Apple M5", wgpu::Backend::Metal, wgpu::DeviceType::IntegratedGpu, "", " ");
        assert_eq!(metal, "Apple M5 (Metal, IntegratedGpu)");
        assert_ne!(metal, vulkan);
        assert!(adapter_context("", wgpu::Backend::Dx12, wgpu::DeviceType::Other, "", "").starts_with("an unnamed adapter (Dx12"));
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
