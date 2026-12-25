//! The previews' one renderer, and which of their panes are on screen.
//!
//! [`install`] runs once, from the app's constructor, with eframe's wgpu
//! render state: it puts the [`Host`] in egui's data and the viewport's GPU
//! resources in egui-wgpu's `CallbackResources`, where the paint callbacks
//! ([`super::view`]) find them. Every window draws with this one host.
//!
//! When eframe replaces a lost GPU device (after sleep, a driver reset) its
//! `Frame::wgpu_generation` goes up and its render state is a new one, with
//! a new egui-wgpu renderer that holds none of this: [`sync_render_state`],
//! run by the app before any view draws, installs the host again on the new
//! device. Worlds, cameras and view states hold nothing of the GPU, so the
//! pages go on, and their pictures are made again as they draw.
//!
//! The host holds no tab. A tab's views claim what the renderer keeps for
//! them ([`Claim`]) and note when they are on screen ([`PaneSeen`]); once per
//! app frame, before anything is drawn, [`begin_app_frame`] tells the renderer
//! which panes are left and lets go of what no living tab claims. So a closed
//! tab only has to be dropped, on whichever thread.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use eframe::egui;
use eframe::egui_wgpu;
use eframe::epaint::mutex::RwLock;

use blam_render::main::load_pool::LoadPool;
use blam_render::main::preview_load::LoadServices;
use blam_render::rasterizer::rasterizer::Gpu;
use blam_render::render::views::render_view::{ViewUse, ViewportResources};
use blam_render::render::views::render_view_frame::{OwnerId, ViewId};
use blam_shade::shader_library::{ShaderLibrary, ShaderLibraryConfig};
use blam_sim::tag_files::TagKit;

use crate::app::model_preview::load::job::{JobCx, drop_off_thread};
use crate::app::ui_kit::pace;

/// How long a pane is off the screen before the renderer lets go of what only
/// it used.
pub(super) const ASLEEP_AFTER: Duration = Duration::from_secs(300);

/// Preserve rapid close/reopen without retaining large compiler allocations
/// for the rest of an editing session.
const MODULE_GRACE: Duration = Duration::from_secs(10);

#[derive(Default)]
struct PreviewOwners {
    tabs: Vec<OwnerId>,
    idle_since: Option<Instant>,
}

impl PreviewOwners {
    fn retire(&mut self, living: &[OwnerId], now: Instant) -> (Vec<OwnerId>, Option<Duration>) {
        let dropped: Vec<_> = self.tabs.extract_if(.., |owner| !living.contains(owner)).collect();
        if !self.tabs.is_empty() {
            self.idle_since = None;
        } else if !dropped.is_empty() {
            self.idle_since = Some(now);
        }
        let remaining = self.idle_since.map(|start| MODULE_GRACE.saturating_sub(now.saturating_duration_since(start)));
        if remaining == Some(Duration::ZERO) {
            self.idle_since = None;
        }
        (dropped, remaining)
    }
}

/// The previews' one renderer, in egui's data. A new device makes a new one.
/// Holds no tab.
pub(in crate::app) struct Host {
    gpu: Gpu,
    /// The format egui's own pass draws into: what the pipelines drawn inside
    /// it are built for.
    target_format: wgpu::TextureFormat,
    /// Why the viewport's pipelines could not be made (a validation error
    /// caught at install), if so; the views show it in place of a picture.
    failure: Option<String>,
    /// The app's egui-wgpu renderer, holding the viewport resources. Weak:
    /// the resources' repaint hook holds the context, which holds this.
    renderer: Weak<RwLock<egui_wgpu::Renderer>>,
    /// The panes of all open tabs, in every window.
    panes: Mutex<Vec<(ViewId, Weak<PaneSeen>)>>,
    /// Who drew or loaded through the renderer, until it let go of them.
    owners: Mutex<PreviewOwners>,
    app_frame: AtomicU64,
    /// The device generation it was installed for (eframe's
    /// `Frame::wgpu_generation`: how many lost devices eframe replaced).
    generation: u64,
    shaders: ShaderLibrary,
}

impl Host {
    pub(in crate::app) fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    /// The number of the app frame being drawn: one count for all windows.
    /// Not egui's pass number: a discarded pass draws the same app frame
    /// again.
    pub(in crate::app) fn app_frame(&self) -> u64 {
        self.app_frame.load(Ordering::Relaxed)
    }

    /// Read access. Never from inside a paint callback (egui's renderer is
    /// locked there). `None`: no device.
    pub(in crate::app) fn with_viewport<R>(&self, f: impl FnOnce(&ViewportResources) -> R) -> Option<R> {
        let renderer = self.renderer.upgrade()?;
        let locked = renderer.read();
        let viewport = locked.callback_resources.get::<ViewportResources>()?;
        Some(f(viewport))
    }

    /// Only from `Baboon::update_previews`, before any pane is drawn.
    pub(in crate::app) fn with_viewport_mut<R>(&self, f: impl FnOnce(&mut ViewportResources) -> R) -> Option<R> {
        let renderer = self.renderer.upgrade()?;
        let mut locked = renderer.write();
        let viewport = locked.callback_resources.get_mut::<ViewportResources>()?;
        Some(f(viewport))
    }

    /// Everything a load of `owner` needs; called on the worker, inside the
    /// job. `kit` is the page's of the moment the job started.
    pub(in crate::app) fn load_services(&self, owner: OwnerId, kit: TagKit, cx: &JobCx) -> LoadServices {
        // What the load sends ahead is the tab's before it has a pane.
        self.note_owner(owner);
        LoadServices {
            kit,
            shaders: self.shaders.clone(),
            sink: self.with_viewport(|viewport| viewport.request_sink(owner)),
            cancel: cx.cancel.clone(),
            progress: Arc::clone(&cx.progress),
            pool: LoadPool::for_app(),
        }
    }

    /// The process's one library of translated shaders, the HUD's too. A new
    /// device keeps it.
    pub(in crate::app) fn shaders(&self) -> &ShaderLibrary {
        &self.shaders
    }

    /// The format of the windows: what a pipeline drawn inside egui's pass is
    /// made for.
    pub(in crate::app) fn target_format(&self) -> wgpu::TextureFormat {
        self.target_format
    }

    /// Which device this is the host of; the next one has a higher number.
    pub(in crate::app::model_preview) fn generation(&self) -> u64 {
        self.generation
    }

    /// Why nothing at all can be drawn, with the adapter's name; `None` when
    /// the renderer started.
    pub(super) fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// `pane` belongs to `owner`: the renderer keeps what it draws for as long
    /// as both live.
    pub(super) fn note_pane(&self, owner: OwnerId, pane: &Arc<PaneSeen>) {
        self.note_owner(owner);
        let mut panes = lock(&self.panes);
        if !panes.iter().any(|(id, _)| *id == pane.id) {
            panes.push((pane.id, Arc::downgrade(pane)));
        }
    }

    /// `pane` is on screen in this app frame.
    pub(super) fn note_drawn(&self, pane: &PaneSeen) {
        pane.note_drawn(self.app_frame());
    }

    fn note_owner(&self, owner: OwnerId) {
        let mut owners = lock(&self.owners);
        if !owners.tabs.contains(&owner) {
            owners.tabs.push(owner);
            owners.idle_since = None;
        }
    }

    /// The owners whose tab is gone, taken out of the list.
    fn take_dropped_owners(&self) -> (Vec<OwnerId>, Option<Duration>) {
        let living = lock(&LIVING);
        lock(&self.owners).retire(&living, Instant::now())
    }

    /// Whether the next app frame has something to tell the renderer: a tab
    /// was closed, or a pane that was on screen in the last two app frames is
    /// not in this one.
    fn has_news(&self) -> bool {
        let app_frame = self.app_frame();
        let closed = || {
            let living = lock(&LIVING);
            lock(&self.owners).tabs.iter().any(|owner| !living.contains(owner))
        };
        let left = |pane: &PaneSeen| {
            let drawn = pane.drawn();
            drawn < app_frame && use_of(app_frame, drawn, Duration::ZERO) == ViewUse::Visible
        };
        lock(&self.panes).iter().any(|(_, pane)| pane.upgrade().is_none_or(|pane| left(&pane))) || closed()
    }
}

/// One pane as the host knows it: held by the pane's view, so it goes with
/// the tab.
pub(super) struct PaneSeen {
    id: ViewId,
    /// The app frame it was last on screen in, 0 before that.
    drawn: AtomicU64,
    /// When that was; before that, when the pane was made.
    at: Mutex<Instant>,
}

impl PaneSeen {
    /// A pane with a view of its own, not on screen yet.
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self { id: ViewId(next_id()), drawn: AtomicU64::new(0), at: Mutex::new(Instant::now()) })
    }

    pub(super) fn id(&self) -> ViewId {
        self.id
    }

    /// The app frame it was last on screen in, 0 before that.
    pub(super) fn drawn(&self) -> u64 {
        self.drawn.load(Ordering::Relaxed)
    }

    pub(super) fn note_drawn(&self, app_frame: u64) {
        self.drawn.store(app_frame, Ordering::Relaxed);
        *lock(&self.at) = Instant::now();
    }

    /// How long ago that was.
    pub(super) fn unseen(&self) -> Duration {
        lock(&self.at).elapsed()
    }
}

/// A tab's claim on what the renderer keeps for it. Dropping it, on whichever
/// thread, is all it takes to let go: the next [`begin_app_frame`] finds the
/// claim gone, also after another device took the renderer's place.
pub(super) struct Claim(OwnerId);

/// The claims there are, of all hosts of the process.
static LIVING: Mutex<Vec<OwnerId>> = Mutex::new(Vec::new());

impl Default for Claim {
    fn default() -> Self {
        let owner = OwnerId(next_id());
        lock(&LIVING).push(owner);
        Self(owner)
    }
}

impl Claim {
    pub(super) fn owner(&self) -> OwnerId {
        self.0
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        lock(&LIVING).retain(|owner| *owner != self.0);
    }
}

/// A number no other view or owner of the process has.
fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a pane last drawn in `drawn`, `unseen` ago, is to the renderer in
/// `app_frame`.
fn use_of(app_frame: u64, drawn: u64, unseen: Duration) -> ViewUse {
    if drawn + 2 >= app_frame {
        ViewUse::Visible
    } else if unseen < ASLEEP_AFTER {
        ViewUse::Hidden
    } else {
        ViewUse::Asleep
    }
}

/// Called by `Baboon::update_previews` only: counts the app frame, lets go of
/// closed tabs, tells the renderer which panes exist and whether each is on
/// screen: drawn in one of the last two app frames, not, or not for five
/// minutes.
pub(in crate::app) fn begin_app_frame(ctx: &egui::Context) {
    // egui runs the app's logic again with each pass it repeats.
    if ctx.current_pass_index() > 0 {
        return;
    }
    let Some(host) = host(ctx) else { return };
    let app_frame = host.app_frame.fetch_add(1, Ordering::Relaxed) + 1;
    let (mut views, mut gone) = (Vec::new(), Vec::new());
    // When the next hidden pane falls asleep.
    let mut wake: Option<Duration> = None;
    lock(&host.panes).retain(|(id, pane)| {
        let Some(pane) = pane.upgrade() else {
            gone.push(*id);
            return false;
        };
        let unseen = pane.unseen();
        let seen = use_of(app_frame, pane.drawn(), unseen);
        if seen == ViewUse::Hidden {
            let left = ASLEEP_AFTER.saturating_sub(unseen).max(Duration::from_secs(1));
            wake = Some(wake.map_or(left, |wake| wake.min(left)));
        }
        views.push((*id, seen));
        true
    });
    let (dropped, modules) = host.take_dropped_owners();
    let retired = host.with_viewport_mut(|viewport| {
        for view in gone {
            viewport.forget_hud_view(view);
        }
        for owner in dropped {
            let _ = viewport.release_owner(owner);
        }
        viewport.begin_app_frame(app_frame, &views);
        modules != Some(Duration::ZERO) || viewport.retire_idle_modules()
    });
    if modules == Some(Duration::ZERO) {
        if retired == Some(false) {
            // A late worker can publish a module even though its pipeline
            // owner was released. Re-arm once; a new owner cancels the timer.
            lock(&host.owners).idle_since = Some(Instant::now());
            wake = Some(wake.map_or(MODULE_GRACE, |left| left.min(MODULE_GRACE)));
        } else if lock(&LIVING).is_empty() {
            let shaders = host.shaders().clone();
            crate::app::shell::worker::spawn_background("retiring idle preview caches", move || {
                if lock(&LIVING).is_empty() {
                    // Keep a small hot set alongside the reusable disk packs.
                    shaders.trim(4 << 20);
                    crate::core::source::store::trim_idle_preview_data();
                }
            });
        }
    }
    if let Some(left) = modules.filter(|left| !left.is_zero()) {
        wake = Some(wake.map_or(left, |wake| wake.min(left)));
    }
    if let Some(left) = wake {
        // Not a pace: one frame, minutes from now, in an app nobody touches.
        ctx.request_repaint_after_for(left, egui::ViewportId::ROOT);
    }
}

/// Wakes the app once more after a tab was hidden or closed: a page that is
/// not drawn asks for no frame, and without one [`begin_app_frame`] could not
/// tell the renderer.
struct PaneWatch;

impl egui::Plugin for PaneWatch {
    fn debug_name(&self) -> &'static str {
        "baboon-preview-panes"
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        // The other windows are drawn inside the root's pass.
        if ctx.viewport_id() == egui::ViewportId::ROOT && host(ctx).is_some_and(|host| host.has_news()) {
            pace::answer(ctx);
        }
    }
}

/// An adapter in a person's words: its name, backend and kind, and its driver
/// when the backend names one.
fn adapter_context(gpu: &Gpu) -> String {
    let info = &gpu.info;
    describe_adapter(&info.name, info.backend, info.device_type, &info.driver, &info.driver_info)
}

pub(in crate::app) fn graphics_adapter(ctx: &egui::Context) -> Option<String> {
    host(ctx).map(|host| adapter_context(&host.gpu))
}

fn describe_adapter(name: &str, backend: wgpu::Backend, device_type: wgpu::DeviceType, driver: &str, driver_info: &str) -> String {
    let name = if name.trim().is_empty() { "an unnamed adapter" } else { name.trim() };
    let mut text = format!("{name} ({backend:?}, {device_type:?})");
    let driver: Vec<&str> = [driver, driver_info].into_iter().map(str::trim).filter(|part| !part.is_empty()).collect();
    if !driver.is_empty() {
        text.push_str(", driver ");
        text.push_str(&driver.join(" "));
    }
    text
}

/// The library every host shares: translated text belongs to the shader files
/// it was made from, not to a device.
fn shader_library() -> ShaderLibrary {
    static LIBRARY: OnceLock<ShaderLibrary> = OnceLock::new();
    let library = LIBRARY.get_or_init(|| {
        ShaderLibrary::new(ShaderLibraryConfig { folder: Some(shader_folder()), disk_bytes: 512 << 20, memory_bytes: 64 << 20 })
    });
    library.clone()
}

/// Baboon's data folder; for tests the temp folder, so that none fills the
/// developer's cache.
fn shader_folder() -> std::path::PathBuf {
    #[cfg(test)]
    {
        std::env::var_os("BABOON_TEST_SHADER_DIR")
            .filter(|path| !path.is_empty())
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("baboon-tests").join("shader_translations"))
    }
    #[cfg(not(test))]
    {
        crate::core::storage::data_path("shader_translations")
    }
}

fn pipeline_folder() -> std::path::PathBuf {
    #[cfg(test)]
    {
        // A cold/reopen benchmark spans processes. Ordinary tests still
        // get an isolated folder and never touch the installed app's list.
        std::env::var_os("BABOON_TEST_PIPELINE_DIR")
            .filter(|path| !path.is_empty())
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join(format!("baboon-tests-{}", std::process::id())).join("render_pipelines"))
    }
    #[cfg(not(test))]
    {
        crate::core::storage::data_path("render_pipelines")
    }
}

/// How many texture decoders the app runs: half the machine's threads, 3 to
/// 6. A view is shown only once every texture it can draw is decoded, so
/// decoding is most of the wait on a level with many textures.
fn texture_decoders() -> usize {
    std::thread::available_parallelism().map_or(3, |threads| threads.get() / 2).clamp(3, 6)
}

fn host_id() -> egui::Id {
    egui::Id::unique("baboon-preview-host")
}

/// Install the renderer on egui's device.
pub(in crate::app) fn install(ctx: &egui::Context, render_state: &egui_wgpu::RenderState) {
    install_generation(ctx, render_state, 0);
}

/// Install the renderer again when eframe replaced a lost GPU device:
/// `generation` (eframe's `Frame::wgpu_generation`) is not the one the host
/// was installed for, and `render_state` is the new device's. True when it
/// installed; nothing when the generation is the host's, or there is no
/// render state (eframe has no device yet). Run before any view adds a paint
/// callback.
pub(in crate::app) fn sync_render_state(ctx: &egui::Context, render_state: Option<&egui_wgpu::RenderState>, generation: u64) -> bool {
    let Some(render_state) = render_state else {
        return false;
    };
    if host(ctx).is_some_and(|host| host.generation == generation) {
        return false;
    }
    eprintln!("The graphics device was replaced (generation {generation}): installing the preview renderer again");
    install_generation(ctx, render_state, generation);
    ctx.request_repaint();
    true
}

fn install_generation(ctx: &egui::Context, render_state: &egui_wgpu::RenderState, generation: u64) {
    let gpu = Gpu::from_host(render_state.device.clone(), render_state.queue.clone(), &render_state.adapter);
    eprintln!("Graphics adapter (generation {generation}): {}", adapter_context(&gpu));
    let mut viewport = ViewportResources::with_texture_workers(&gpu, render_state.target_format, texture_decoders());
    // Pipelines, textures and read-backs land on workers: each lets the view
    // that waits for it draw.
    let wake = ctx.clone();
    viewport.repaint_on_pipelines(Arc::new(move || pace::answer(&wake)));
    let failure = viewport.failure().map(|why| format!("the renderer could not start: {why} ({})", adapter_context(&gpu)));
    if failure.is_none() {
        viewport.keep_pipelines_in(&pipeline_folder());
    }

    let old = host(ctx);
    let old_viewport = old.as_ref().and_then(|old| old.renderer.upgrade()).and_then(|renderer| renderer.write().callback_resources.remove::<ViewportResources>());
    // The tabs go on: their panes, claims and frames count from where they
    // are.
    let panes = old.as_ref().map(|old| std::mem::take(&mut *lock(&old.panes))).unwrap_or_default();
    let owners = old.as_ref().map(|old| std::mem::take(&mut *lock(&old.owners))).unwrap_or_default();
    let app_frame = old.as_ref().map_or(0, |old| old.app_frame());
    let host = Arc::new(Host {
        gpu,
        target_format: render_state.target_format,
        failure,
        renderer: Arc::downgrade(&render_state.renderer),
        panes: Mutex::new(panes),
        owners: Mutex::new(owners),
        app_frame: AtomicU64::new(app_frame),
        generation,
        shaders: shader_library(),
    });
    render_state.renderer.write().callback_resources.insert(viewport);
    ctx.data_mut(|data| data.insert_temp(host_id(), host));
    ctx.add_plugin(PaneWatch);
    if old.is_some() {
        drop_off_thread((old, old_viewport), 0);
    }
}

/// The device generation the installed host was installed for, if any.
#[cfg(test)]
pub(super) fn generation(ctx: &egui::Context) -> Option<u64> {
    host(ctx).map(|host| host.generation)
}

/// Lose the GPU device the host draws with, for checking the recovery in
/// the real app (a debug build's Help menu, or any build's with
/// `BABOON_DEBUG_DEVICE_LOSS=1`). eframe then makes a new device and
/// [`sync_render_state`] installs the host on it. False when there is no
/// host to lose.
pub(in crate::app) fn simulate_device_loss(ctx: &egui::Context) -> bool {
    let Some(host) = host(ctx) else { return false };
    eprintln!("Simulating a lost graphics device: destroying {}", adapter_context(&host.gpu));
    host.gpu.device.destroy();
    ctx.request_repaint();
    true
}

/// Whether the Help menu offers [`simulate_device_loss`].
pub(in crate::app) fn device_loss_simulation_offered() -> bool {
    cfg!(debug_assertions) || std::env::var_os("BABOON_DEBUG_DEVICE_LOSS").is_some_and(|value| value == "1")
}

/// Whether the renderer is installed.
pub(in crate::app) fn active(ctx: &egui::Context) -> bool {
    host(ctx).is_some()
}

/// The installed renderer, if any.
pub(in crate::app) fn host(ctx: &egui::Context) -> Option<Arc<Host>> {
    ctx.data(|data| data.get_temp::<Arc<Host>>(host_id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiler_retirement_needs_a_full_idle_interval_after_the_last_tab() {
        let now = Instant::now();
        let (a, b) = (OwnerId(1), OwnerId(2));
        let mut owners = PreviewOwners { tabs: vec![a, b], ..Default::default() };
        assert_eq!(owners.retire(&[b], now), (vec![a], None));
        assert_eq!(owners.retire(&[], now), (vec![b], Some(MODULE_GRACE)));
        owners.tabs.push(a);
        assert_eq!(owners.retire(&[a], now + MODULE_GRACE), (vec![], None));
        assert_eq!(owners.retire(&[], now + MODULE_GRACE), (vec![a], Some(MODULE_GRACE)));
        assert_eq!(owners.retire(&[], now + MODULE_GRACE * 2), (vec![], Some(Duration::ZERO)));
        assert_eq!(owners.retire(&[], now + MODULE_GRACE * 3), (vec![], None));
    }

    /// The adapter's words: its name, backend and kind, and the driver
    /// only when the backend names one (Metal names none: the control).
    #[test]
    fn a_failure_names_the_adapter_and_its_backend() {
        let vulkan = describe_adapter("NVIDIA GeForce RTX 4070", wgpu::Backend::Vulkan, wgpu::DeviceType::DiscreteGpu, "NVIDIA", "560.94");
        assert_eq!(vulkan, "NVIDIA GeForce RTX 4070 (Vulkan, DiscreteGpu), driver NVIDIA 560.94");
        let metal = describe_adapter("Apple M5", wgpu::Backend::Metal, wgpu::DeviceType::IntegratedGpu, "", " ");
        assert_eq!(metal, "Apple M5 (Metal, IntegratedGpu)");
        assert!(describe_adapter("", wgpu::Backend::Dx12, wgpu::DeviceType::Other, "", "").starts_with("an unnamed adapter (Dx12"));
    }

    /// With no render state (eframe has no device yet after a loss) the hook
    /// installs nothing, at any generation.
    #[test]
    fn without_a_render_state_the_hook_installs_nothing() {
        let ctx = egui::Context::default();
        for generation in [0, 1, 7] {
            assert!(!sync_render_state(&ctx, None, generation));
        }
        assert!(!active(&ctx));
        assert_eq!(generation(&ctx), None);
        assert!(!simulate_device_loss(&ctx), "nothing to lose");
        begin_app_frame(&ctx);
    }

    #[test]
    fn a_pane_is_hidden_after_two_app_frames_and_asleep_after_five_minutes() {
        let soon = Duration::from_secs(1);
        assert_eq!(use_of(10, 9, soon), ViewUse::Visible);
        assert_eq!(use_of(10, 8, ASLEEP_AFTER), ViewUse::Visible, "still on screen in an app that stood idle");
        assert_eq!(use_of(10, 7, soon), ViewUse::Hidden);
        assert_eq!(use_of(10, 7, ASLEEP_AFTER), ViewUse::Asleep);
    }

    #[test]
    fn a_claim_lives_as_long_as_its_tab() {
        let (kept, closed) = (Claim::default(), Claim::default());
        assert_ne!(kept.owner(), closed.owner());
        let gone = closed.owner();
        std::thread::spawn(move || drop(closed)).join().expect("the thread ends");
        let living = lock(&LIVING);
        assert!(living.contains(&kept.owner()) && !living.contains(&gone));
    }
}
