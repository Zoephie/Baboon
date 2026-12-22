//! The installed renderer, and per-tab state kept in egui memory by tag.
//! Owned by B-4.
//!
//! [`install`] runs once, from the app's constructor, with eframe's wgpu
//! render state: `None` when the app runs on glow, which leaves the host
//! uninstalled and [`active`] false, so the GL preview draws as before. On
//! wgpu it puts the [`Host`] in egui memory and the viewport's GPU resources
//! in egui-wgpu's `CallbackResources`, where the paint callback finds them.
//!
//! When eframe replaces a lost GPU device (after sleep, a driver reset) its
//! `Frame::wgpu_generation` goes up and its render state is a new one, with
//! a new egui-wgpu renderer that holds none of this: [`sync_render_state`],
//! run by the app before any view draws, installs the host again on the new
//! device. The views keep their CPU state (tags, levels, scenes, cameras,
//! edits), and their GPU state is made again from it as they draw.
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

use blam_render::render::views::render_view::ViewportResources;
use blam_render::rasterizer::rasterizer::Gpu;

use crate::app::model_preview::hud::{HudViewLifecycle, HudViews};

/// The renderer as installed: egui's device, and the format egui's own pass
/// draws into, which the viewport's last pipeline is built for.
pub struct Host {
    pub gpu: Gpu,
    /// The format egui's own pass draws into: what the HUD Preview's
    /// pipelines, drawn inside it, are built for.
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
    /// The HUD views submitted to this device, independent of tab CPU state.
    pub(in crate::app::model_preview) hud_views: eframe::epaint::mutex::Mutex<HudViews>,
    /// Tokens of [`GpuOwner`]s dropped since the last [`free_closed_tabs`].
    /// Carried over to the host installed after a lost device: owners that
    /// drew before keep pushing into the queue they took then.
    dropped: Arc<Mutex<Vec<u64>>>,
    /// The device generation it was installed for (eframe's
    /// `Frame::wgpu_generation`: how many lost devices eframe replaced).
    generation: u64,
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
    install_render_state(ctx, render_state, 0);
}

/// Install the renderer again when eframe replaced a lost GPU device:
/// `generation` (eframe's `Frame::wgpu_generation`) is not the one the host
/// was installed for, and `render_state` is the new device's. True when it
/// installed; nothing when the generation is the host's, or there is no
/// render state (eframe has no device yet, or the app runs without wgpu).
///
/// The new host gets a new `Gpu` and new viewport resources in the new
/// egui-wgpu renderer, and keeps the old host's queue of dropped owners.
/// Every view's GPU state (targets, textures, meshes, pipelines) is made
/// again from its CPU state as it draws; the old resources go with the old
/// renderer. Run before any view adds a paint callback.
pub fn sync_render_state(ctx: &egui::Context, render_state: Option<&egui_wgpu::RenderState>, generation: u64) -> bool {
    let Some(render_state) = render_state else {
        return false;
    };
    if host(ctx).is_some_and(|host| host.generation == generation) {
        return false;
    }
    eprintln!("The graphics device was replaced (generation {generation}): installing the preview renderer again");
    install_render_state(ctx, render_state, generation);
    ctx.request_repaint();
    true
}

fn install_render_state(ctx: &egui::Context, render_state: &egui_wgpu::RenderState, generation: u64) {
    let dropped = host(ctx).map(|old| Arc::clone(&old.dropped)).unwrap_or_default();
    let mut resources = install_host(
        ctx,
        Gpu::from_host(render_state.device.clone(), render_state.queue.clone(), &render_state.adapter),
        render_state.target_format,
        dropped,
        generation,
    );
    // The app decodes textures off the UI thread (LOAD-PERF H); the
    // harnesses' `install_on` keeps decoding where a frame asks, so their
    // single frames draw whole.
    // The renderer's bitmap reads share the tag store's parse (the app's
    // render host), the host passed before the decoders take it.
    resources.read_tags_through(crate::app::model_preview::load::render_host::render_host());
    resources.decode_textures_on_workers(blam_render::cache::texture_cache::app_decoders());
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
#[cfg(test)]
pub fn install_on(ctx: &egui::Context, gpu: Gpu, target_format: wgpu::TextureFormat) -> ViewportResources {
    install_host(ctx, gpu, target_format, Arc::default(), 0)
}

fn install_host(ctx: &egui::Context, gpu: Gpu, target_format: wgpu::TextureFormat, dropped: Arc<Mutex<Vec<u64>>>, generation: u64) -> ViewportResources {
    let mut resources = ViewportResources::new(&gpu, target_format);
    // Pipelines build on workers; each one landing repaints, so a level
    // shown while they build fills in as they finish (LOAD-PERF A).
    let repaint_ctx = ctx.clone();
    resources.repaint_on_pipelines(Arc::new(move || repaint_ctx.request_repaint()));
    let failure = resources.failure().map(str::to_owned);
    let released = resources.release_queue();
    let host = Arc::new(Host {
        gpu,
        target_format,
        failure,
        released,
        renderer: OnceLock::new(),
        hud_views: Default::default(),
        dropped,
        generation,
    });
    ctx.data_mut(|data| data.insert_temp(host_id(), host));
    ctx.add_plugin(HudViewLifecycle);
    resources
}

/// The device generation the installed host was installed for, if any.
#[cfg(test)]
pub fn generation(ctx: &egui::Context) -> Option<u64> {
    host(ctx).map(|host| host.generation)
}

/// The tokens in the installed host's queue of dropped owners.
#[cfg(all(test, any(target_os = "macos", windows)))]
pub fn dropped_owners(ctx: &egui::Context) -> Vec<u64> {
    host(ctx).map(|host| host.dropped.lock().unwrap_or_else(PoisonError::into_inner).clone()).unwrap_or_default()
}

/// Lose the GPU device the host draws with, for checking the recovery in
/// the real app (a debug build's Help menu, or any build's with
/// `BABOON_DEBUG_DEVICE_LOSS=1`). eframe then makes a new device and
/// [`sync_render_state`] installs the host on it. False when there is no
/// host to lose.
pub fn simulate_device_loss(ctx: &egui::Context) -> bool {
    let Some(host) = host(ctx) else { return false };
    eprintln!("Simulating a lost graphics device: destroying {}", host.context());
    host.gpu.device.destroy();
    ctx.request_repaint();
    true
}

/// Whether the Help menu offers [`simulate_device_loss`].
pub fn device_loss_simulation_offered() -> bool {
    cfg!(debug_assertions) || std::env::var_os("BABOON_DEBUG_DEVICE_LOSS").is_some_and(|value| value == "1")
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
    let id = tab_state_id::<T>(tag_key);
    ctx.data_mut(|data| {
        note_slot::<T>(data, tag_key, id);
        f(data.get_temp_mut_or_default::<T>(id))
    })
}

/// Find a slot without opening a preview for a tab that has never drawn it.
pub(in crate::app::model_preview::next) fn tab_state<T>(ctx: &egui::Context, tag_key: &str) -> Option<T>
where
    T: Clone + Send + Sync + 'static,
{
    ctx.data(|data| data.get_temp(tab_state_id::<T>(tag_key)))
}

fn tab_state_id<T>(tag_key: &str) -> egui::Id {
    egui::Id::unique(("scenario-preview-next-tab", std::any::type_name::<T>(), tag_key))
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
#[cfg(test)]
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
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

/// Free closed tabs, retired HUD panes, and views whose [`GpuOwner`] was
/// dropped. Run by the app once a frame, before it draws.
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
    let retired_huds = ctx.input(|input| host.hud_views.lock().take_retired(&input.raw.viewports, &dropped));
    if !retired_huds.is_empty()
        && let Some(renderer) = host.renderer.get().and_then(Weak::upgrade)
        && let Some(resources) = renderer.write().callback_resources.get_mut::<ViewportResources>()
    {
        for view in retired_huds {
            resources.forget_hud_view(view);
        }
    }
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

/// An object or HUD preview's claim on the renderer, held by its panel state.
/// The token notes what the preview takes from the shared caches. Dropping it
/// frees the preview's views and what only it used ([`free_closed_tabs`]).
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

    /// With no render state (eframe has no device yet after a loss, or the
    /// app runs without wgpu) the hook installs nothing, at any generation.
    #[test]
    fn without_a_render_state_the_hook_installs_nothing() {
        let ctx = egui::Context::default();
        for generation in [0, 1, 7] {
            assert!(!sync_render_state(&ctx, None, generation));
        }
        assert!(!active(&ctx));
        assert_eq!(generation(&ctx), None);
        assert!(!simulate_device_loss(&ctx), "nothing to lose");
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
