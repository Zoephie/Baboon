//! The views of a preview tab ([`ViewHost`]): one per pane, each with what
//! its camera leads to (exposure, fades, the gate). The one place where the
//! previews hand egui a paint callback.
//!
//! [`ViewHost::show`] is a pane's whole frame. It steps the world, once per
//! app frame whatever the number of panes, makes the view's frame and gives
//! it to a callback, whose `prepare` draws it into the view's own targets
//! and whose `paint` copies the picture into egui's pass. Of a pane where
//! nothing moved, only the last.
//!
//! What the renderer answers (is the picture whole, does it want another
//! frame, did it fail) arrives with the next app frame, so a pane whose
//! frame was made is looked at once more.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use blam_render::interface::chud::chud_draw::HudScene;
use blam_render::interface::chud::chud_rasterizer::{HudFrame, Pixels};
use blam_render::main::load_pool::panic_detail;
use blam_render::main::screenshot::{Snapshot, SnapshotRequest};
use blam_render::render::render_frame_graph::GraphCaps;
use blam_render::render::render_rules::RenderRules;
use blam_render::render::render_world::{RenderWorld, WorldId};
use blam_render::render::views::render_view::ViewportResources;
use blam_render::render::views::render_view_frame::{
    FramePacket, OwnerId, ViewFeedback, ViewFrame, ViewId, ViewInput, ViewProblem, ViewReport, ViewState, WarmFrame,
};
use blam_sim::render::render_view::{View, invert, mat_row, mat_vec};
use eframe::egui;
use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::epaint::PaintCallbackInfo;

use super::clock::WorldMoments;
use super::state::{ASLEEP_AFTER, Claim, Host, PaneSeen, host, lock};
use crate::app::audio::publisher::SceneSound;
use crate::app::ui_kit::pace::{self, Pace};

/// Seconds a pane keeps its size after the last change of it, and the most
/// it does while it is dragged: new targets for each size on the way would
/// cost more than the frames themselves.
const SIZE_RESTS: f64 = 0.1;
const SIZE_HELD: f64 = 0.25;
/// Seconds a timer may be short of what it was set to.
const TIMER_SLACK: f64 = 0.005;
/// How long a HUD that panicked is left alone before another scene of it is
/// tried, so that one that moves does not panic at every frame.
const BROKEN_HUD_RESTS: Duration = Duration::from_secs(2);

/// The views of one preview tab. Dropping it, on any thread, lets go of all
/// the renderer holds for the tab.
#[derive(Default)]
pub(in crate::app) struct ViewHost {
    /// Only worlds reading clock exports need a repaint at a second boundary.
    wall_second: Option<u64>,
    claim: Claim,
    renderer: Weak<Host>,
    panes: Vec<PaneView>,
    /// The world the panes show, from the last [`Self::restart`] or the first
    /// [`Self::show`].
    present: Option<Present>,
    /// The world stepped last, and in which app frame.
    stepped: Option<(WorldId, u64)>,
    /// Revisions the step produced may wait for a pane's draw interval.
    /// Edits between steps need to reach even a slower pane right away.
    observed_revision: u64,
    edit_serial: u64,
    /// Whether anything in the world went on by itself at its last step;
    /// `None`: not known.
    moves: Option<bool>,
    /// The sound moves something, whatever the page's pace.
    live: bool,
    /// The world whose step or frame panicked, and what it said. Not touched
    /// again.
    broken: Option<(WorldId, u64, String)>,
    /// The app frame a pane was last asked for in.
    asked: u64,
    last: Option<ViewId>,
}

#[derive(Clone, Copy)]
struct Present {
    world: WorldId,
    /// It has shown a whole picture in some pane.
    shown: bool,
}

/// One pane for one frame. `rect` lies on whole pixels (edges rounded as egui
/// rounds its viewports); use it, not the asked rectangle, for picking and
/// painting.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct Pane {
    pub(in crate::app) id: ViewId,
    pub(in crate::app) rect: egui::Rect,
    /// Pixels to draw at. While the pane is being resized this is the old
    /// size (100 ms after the last change, at most 250 ms), so build cameras
    /// and pick with it.
    pub(in crate::app) size: [u32; 2],
    pub(in crate::app) pixels_per_point: f32,
}

/// What `show` draws in a pane. Made for the one call, so its size is of no
/// matter.
#[allow(clippy::large_enum_variant)]
pub(in crate::app) enum ViewContent<'a> {
    World(WorldView<'a>),
    /// Drawn straight into egui's pass at whole pixels, without targets of
    /// its own.
    Hud { scene: Arc<HudScene>, whole: egui::Rect, clip: egui::Rect },
}

pub(in crate::app) struct WorldView<'a> {
    pub(in crate::app) world: &'a mut RenderWorld,
    /// `PreviewClock::tick`.
    pub(in crate::app) moments: WorldMoments,
    /// `input.view` made for `Pane::size`; `input.app_frame` is filled in by
    /// `show`.
    pub(in crate::app) input: ViewInput,
    pub(in crate::app) pace: Pace,
    /// The user or a panel changed something since the last frame of this
    /// pane (camera, layers, an edit): draw now, whatever the pace.
    pub(in crate::app) changed: bool,
    /// The tab's sound: `show` drives it before the first step and lets it
    /// hear each step's events. The page itself calls `publish` after `show`,
    /// once `world_shown()`. `None`: the tag has no sound owner.
    pub(in crate::app) sound: Option<&'a mut SceneSound>,
}

/// What stands in the pane now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum PanePicture {
    /// Nothing yet: the caller paints its loading card.
    None,
    /// The last whole picture while a new one is made: the caller may paint
    /// the small ring.
    Held,
    Current,
}

/// Whether a replacement world can take over its page.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::app::model_preview) enum WorldAdoption {
    Waiting,
    Ready,
    Refused(String),
}

impl WorldAdoption {
    fn of_panes(panes: impl IntoIterator<Item = Self>) -> Self {
        let mut any = false;
        let mut waiting = false;
        for pane in panes {
            any = true;
            match pane {
                Self::Ready => {}
                Self::Waiting => waiting = true,
                Self::Refused(why) => return Self::Refused(why),
            }
        }
        if any && !waiting { Self::Ready } else { Self::Waiting }
    }

    fn of_report(report: &ViewReport, world: WorldId) -> Self {
        if report.world != Some(world) {
            return Self::Waiting;
        }
        match &report.problem {
            Some(ViewProblem::Fatal(why) | ViewProblem::OutOfMemory(why)) => Self::Refused(why.clone()),
            Some(ViewProblem::Partial(_)) | None if report.gate.shown => Self::Ready,
            Some(ViewProblem::Partial(_)) | None => Self::Waiting,
        }
    }
}

/// What a pane is found by from frame to frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct PaneName {
    window: egui::ViewportId,
    scope: egui::Id,
    salt: &'static str,
}

/// A view and what it was last drawn with.
struct PaneView {
    name: PaneName,
    seen: Arc<PaneSeen>,
    /// The app frame the page last asked for it in.
    asked: u64,
    size: HeldSize,
    loan: Option<Loan>,
    /// `None` until it first draws a world, and in a HUD's pane.
    state: Option<ViewState>,
    input: Option<ViewInput>,
    frame: Option<Arc<ViewFrame>>,
    /// Goes with `frame`, for as long as that is being drawn.
    warm: Option<Arc<WarmFrame>>,
    /// The callback owns its packet until prepare, or until this pane retires it.
    pending: Weak<Mutex<Option<FramePacket>>>,
    /// The app frame `frame` was made in, and the device it was for.
    built: u64,
    built_at: f64,
    edit_serial: u64,
    device: u64,
    hud: Option<Arc<Mutex<HudSeen>>>,
    /// What failed before the renderer had a frame to report on.
    problem: Option<ViewReport>,
}

/// The view that stood here, or stands beside: its picture is shown until the
/// pane has one of its own.
#[derive(Clone, Copy)]
struct Loan {
    from: ViewId,
    /// The app frame the pane was made in.
    since: u64,
}

/// What the renderer said of a view's last frame.
#[derive(Clone, Copy, Default)]
struct Told {
    world: Option<WorldId>,
    shown: bool,
    wants_frame: bool,
    /// Nothing of that world can be drawn here.
    fatal: bool,
    /// The renderer tries again when some became free, and nothing says when
    /// that is.
    no_memory: bool,
}

impl PaneView {
    fn new(name: PaneName, loan: Option<Loan>) -> Self {
        Self {
            name,
            seen: PaneSeen::new(),
            asked: 0,
            size: HeldSize::default(),
            loan,
            state: None,
            input: None,
            frame: None,
            warm: None,
            pending: Weak::new(),
            built: 0,
            built_at: 0.0,
            edit_serial: 0,
            device: 0,
            hud: None,
            problem: None,
        }
    }

    fn id(&self) -> ViewId {
        self.seen.id()
    }

    fn queue(&mut self, world: &RenderWorld, made: bool) -> Option<WorldPicture> {
        // A repeated pass can use the exact packet if it has not gone to
        // prepare or been discarded with the earlier pass's shapes.
        if made && let Some(packet) = self.pending.upgrade() {
            let still_pending = lock(&packet).is_some();
            if still_pending {
                return Some(WorldPicture { view: self.id(), packet });
            }
        }
        self.retire_packet();
        let packet = world.packet(Arc::clone(self.frame.as_ref()?), self.warm.clone(), self.state.as_ref()?);
        let picture = WorldPicture { view: packet.view, packet: Arc::new(Mutex::new(Some(packet))) };
        self.pending = Arc::downgrade(&picture.packet);
        Some(picture)
    }

    fn retire_packet(&mut self) {
        if let Some(pending) = std::mem::take(&mut self.pending).upgrade() {
            let packet = lock(&pending).take();
            drop(packet);
        }
    }

    fn retire_finished_warm_frame(&mut self) {
        if self.state.as_mut().is_some_and(ViewState::retire_finished_warm_frame) {
            self.warm = None;
        }
    }

    fn was_visible(&self, app_frame: u64, salt: &'static str) -> bool {
        let drawn = self.seen.drawn();
        self.name.salt == salt && drawn != 0 && drawn.checked_add(1) == Some(app_frame)
    }

    fn told(&self) -> Told {
        let Some(state) = &self.state else { return Told::default() };
        state.feedback.read(|report| Told {
            world: report.world,
            shown: report.gate.shown,
            wants_frame: report.wants_frame,
            fatal: matches!(report.problem, Some(ViewProblem::Fatal(_))),
            no_memory: matches!(report.problem, Some(ViewProblem::OutOfMemory(_))),
        })
    }

    /// Whether the last frame was made of `world` as it stands, through
    /// `view`.
    fn shows(&self, world: WorldId, revision: u64, view: &View) -> bool {
        self.frame.as_ref().is_some_and(|frame| frame.world == world && frame.revision == revision)
            && self.input.as_ref().is_some_and(|input| input.view == *view)
    }

    fn fail(&mut self, world: Option<WorldId>, why: &str) {
        let mut report = ViewReport::default();
        report.world = world;
        report.problem = Some(ViewProblem::Fatal(why.to_owned()));
        self.problem = Some(report);
    }
}

impl Drop for PaneView {
    fn drop(&mut self) {
        self.retire_packet();
    }
}

impl ViewHost {
    pub(in crate::app) fn owner(&self) -> OwnerId {
        self.claim.owner()
    }

    /// The pane at `rect`. `salt` names it within its page ("level",
    /// "object", "hud"); with the scope of `ui` and the window it is the
    /// pane's name for life. A pane that comes up under another name while
    /// the old one goes (the tab was moved, the layout split) is the same
    /// view.
    pub(in crate::app) fn pane(&mut self, ui: &egui::Ui, rect: egui::Rect, salt: &'static str) -> Pane {
        let ctx = ui.ctx();
        let host = host(ctx);
        let app_frame = host.as_ref().map_or(0, |host| host.app_frame());
        let name = PaneName { window: ctx.viewport_id(), scope: ui.scope_id(), salt };
        let index = self.place(name, app_frame);
        let pixels_per_point = ctx.pixels_per_point();
        let rect = on_pixels(rect, pixels_per_point);
        let wanted = [rect.width(), rect.height()].map(|side| (side * pixels_per_point).round().max(1.0) as u32);
        let owner = self.claim.owner();
        let view = &mut self.panes[index];
        let away = view.asked + 1 < app_frame;
        view.asked = app_frame;
        self.asked = app_frame;
        let size = view.size.follow(wanted, ctx.input(|input| input.time), away);
        if size != wanted {
            pace::pace(ctx, Pace::Waiting);
        }
        if let Some(host) = &host {
            host.note_pane(owner, &view.seen);
        }
        Pane { id: view.id(), rect, size, pixels_per_point }
    }

    /// The view called `name`, made if there is none.
    fn place(&mut self, name: PaneName, app_frame: u64) -> usize {
        if self.asked != app_frame {
            for view in &mut self.panes {
                // Reports are back for the last app frame, including a pane
                // that finished warming just before it went off screen.
                view.retire_finished_warm_frame();
            }
        }
        // A second pane of the tab that was closed long ago.
        if self.panes.len() > 1 {
            let newest = self.asked;
            self.panes.retain(|view| view.name == name || view.asked == newest || view.seen.unseen() < ASLEEP_AFTER);
        }
        if let Some(index) = self.panes.iter().position(|view| view.name == name) {
            return self.take_over(index, app_frame);
        }
        let latest = (0..self.panes.len()).filter(|index| self.panes[*index].name.salt == name.salt).max_by_key(|index| self.panes[*index].asked);
        if let Some(index) = latest
            && self.panes[index].asked + 1 < app_frame
        {
            // It is not on screen any more: the tab went on from there.
            self.panes[index].name = name;
            return index;
        }
        // The other one was on screen a moment ago. Whether it still is shows
        // when this app frame is over.
        let loan = latest.map(|index| Loan { from: self.panes[index].id(), since: app_frame });
        self.panes.push(PaneView::new(name, loan));
        self.panes.len() - 1
    }

    /// If the pane at `index` was made in the app frame in which the one that
    /// lends it its picture went, it is that one, moved: its view goes on.
    fn take_over(&mut self, index: usize, app_frame: u64) -> usize {
        let Some(loan) = self.panes[index].loan else { return index };
        let Some(from) = self.index(loan.from) else {
            self.panes[index].loan = None;
            return index;
        };
        if app_frame == loan.since || self.panes[from].asked >= loan.since {
            return index;
        }
        self.panes[from].name = self.panes[index].name;
        // It was on screen all the time, at the size the new pane has.
        self.panes[from].asked = self.panes[index].asked;
        self.panes[from].size = self.panes[index].size;
        if self.last == Some(self.panes[index].id()) {
            self.last = Some(loan.from);
        }
        self.panes.remove(index);
        if from > index { from - 1 } else { from }
    }

    fn index(&self, pane: ViewId) -> Option<usize> {
        self.panes.iter().position(|view| view.id() == pane)
    }

    fn view(&self, pane: ViewId) -> Option<&PaneView> {
        self.panes.iter().find(|view| view.id() == pane)
    }

    /// Step the world, once per piece of `moments` (first pane of the tab in
    /// an app frame only; its eyes are this view, then the other visible
    /// panes' views of the last app frame), build the frame, add the
    /// callback, ask for the next frame. Skips all but painting when the pane
    /// is not due, unchanged and has a picture. A panic in here becomes a
    /// [`ViewProblem::Fatal`] of this world.
    pub(in crate::app) fn show(&mut self, ui: &mut egui::Ui, pane: &Pane, content: ViewContent<'_>) -> PanePicture {
        let Some(host) = host(ui.ctx()) else { return PanePicture::None };
        self.renderer = Arc::downgrade(&host);
        let Some(index) = self.index(pane.id) else { return PanePicture::None };
        if !ui.is_rect_visible(pane.rect) || pace::window_hidden(ui.ctx()) {
            return self.picture(&host, index).0;
        }
        self.on_screen(&host, index);
        if let Some(why) = host.failure() {
            let world = match &content {
                ViewContent::World(view) => Some(view.world.id),
                ViewContent::Hud { .. } => None,
            };
            self.panes[index].fail(world, why);
            self.panes[index].device = host.generation();
            return PanePicture::None;
        }
        match content {
            ViewContent::World(view) => self.show_world(ui, &host, index, pane, view),
            ViewContent::Hud { scene, whole, clip } => self.show_hud(ui, &host, index, pane, scene, [whole, clip]),
        }
    }

    fn show_world(&mut self, ui: &egui::Ui, host: &Host, index: usize, pane: &Pane, content: WorldView<'_>) -> PanePicture {
        let world = content.world.id;
        if self.present.is_none_or(|present| present.world != world) {
            self.restart(content.world);
        }
        if let Some((broken, device, why)) = &self.broken
            && *broken == world && *device == host.generation()
        {
            self.panes[index].fail(Some(world), why);
            return self.paint_kept(ui, host, index, pane);
        }
        self.panes[index].problem = None;
        self.panes[index].hud = None;
        match catch_unwind(AssertUnwindSafe(|| self.draw(ui, host, index, pane, content))) {
            Ok(picture) => picture,
            Err(panic) => {
                let why = panic_detail(&*panic).to_owned();
                self.panes[index].fail(Some(world), &why);
                self.panes[index].device = host.generation();
                self.broken = Some((world, host.generation(), why));
                self.paint_kept(ui, host, index, pane)
            }
        }
    }

    fn draw(&mut self, ui: &egui::Ui, host: &Host, index: usize, pane: &Pane, content: WorldView<'_>) -> PanePicture {
        let WorldView { world, moments, mut input, pace, mut changed, sound } = content;
        let ctx = ui.ctx();
        let app_frame = host.app_frame();
        let told = self.panes[index].told();
        let of_this_world = told.world == Some(world.id);
        // On this device: what a lost one broke works on the next.
        let tried = |view: &PaneView| view.device == host.generation() && view.input.as_ref().is_some_and(|last| last.view.size == input.view.size);
        if of_this_world && told.fatal && tried(&self.panes[index]) {
            return self.paint_kept(ui, host, index, pane);
        }
        if world.objects.uses_wall_clock() {
            let now = SystemTime::now();
            if let Ok(elapsed) = now.duration_since(UNIX_EPOCH) {
                ctx.request_repaint_after(Duration::from_secs(1) - Duration::from_nanos(u64::from(elapsed.subsec_nanos())));
                if self.wall_second != Some(elapsed.as_secs())
                    && let Some(time) = crate::core::local_time::calendar(now)
                {
                    self.wall_second = Some(elapsed.as_secs());
                    Arc::make_mut(&mut world.objects).set_wall_clock(blam_sim::objects::object_functions::WallClock {
                        month: (time.tm_mon + 1) as u8,
                        day: time.tm_mday as u8,
                        hour: time.tm_hour as u8,
                        minute: time.tm_min as u8,
                        second: time.tm_sec as u8,
                    });
                    changed = true;
                }
            }
        } else {
            self.wall_second = None;
        }
        if changed {
            self.moves = None;
        }

        let (picture, _) = self.picture(host, index);
        self.note_picture(picture);
        let settled = picture == PanePicture::Current && !told.wants_frame && !told.no_memory;
        let revision = world.revision();
        if revision != self.observed_revision {
            self.observed_revision = revision;
            self.edit_serial = self.edit_serial.wrapping_add(1);
        }
        let now = ctx.input(|input| input.time);
        let view = &self.panes[index];
        let within_interval = pace::interval(ctx, pace).is_some_and(|every| now - view.built_at + TIMER_SLACK < every.as_secs_f64());
        if settled && !changed && tried(view) && view.built != app_frame && view.edit_serial == self.edit_serial && within_interval
            && view.input.as_ref().is_some_and(|last| last.view == input.view)
        {
            self.go_on(ctx, pace, &moments);
            return self.paint_kept(ui, host, index, pane);
        }
        let moving = moments.iter().any(|moment| moment.dt > 0.0);
        let due = changed || moving || !settled || !self.panes[index].shows(world.id, revision, &input.view);
        if due && !moments.early && self.stepped != Some((world.id, app_frame)) {
            self.stepped = Some((world.id, app_frame));
            let eyes = self.eyes(index, input.view, app_frame);
            world.every_cluster = input.all_clusters || self.panes.iter().filter_map(|pane| pane.input.as_ref()).any(|last| last.all_clusters);
            self.observed_revision = self.step(ctx, world, &moments, sound, &eyes, revision);
        }
        let same = !changed && self.panes[index].shows(world.id, self.observed_revision, &input.view);
        // Made in this app frame, by a pass egui threw away: it is still to
        // be drawn.
        let made = same && self.panes[index].built == app_frame && tried(&self.panes[index]);
        if same && settled && !made {
            self.go_on(ctx, pace, &moments);
            return self.paint_kept(ui, host, index, pane);
        }

        let owner = self.claim.owner();
        let view = &mut self.panes[index];
        let id = view.id();
        let state = view.state.get_or_insert_with(|| ViewState::new(id, owner, world));
        if !made {
            input.app_frame = app_frame;
            let hdr = ViewportResources::hdr_format(host.gpu(), RenderRules::of(world.assets.game).hdr);
            let caps = GraphCaps::of(host.gpu(), hdr, pane.size);
            view.frame = Some(world.view_frame(state, &input, &caps));
            view.warm = world.warm_frame(state, &input, &caps);
            view.input = Some(input);
            view.built = app_frame;
            view.built_at = now;
            view.edit_serial = self.edit_serial;
            view.device = host.generation();
        }
        if let Some(picture) = view.queue(world, made) {
            if view.loan.is_some() {
                // Under this view's own picture, which covers it once whole.
                self.paint_lent(ui, host, index, pane);
            }
            ui.painter().add(egui_wgpu::Callback::new_paint_callback(pane.rect, picture));
        }
        if of_this_world && told.no_memory {
            pace::pace(ctx, Pace::Waiting);
        } else if !self.go_on(ctx, pace, &moments) || !settled {
            // What the renderer says of this frame is there at the next.
            pace::pace(ctx, Pace::Moving);
        }
        picture
    }

    /// Advance the world by the app frame's moments, and the sound with it.
    fn step(&mut self, ctx: &egui::Context, world: &mut RenderWorld, moments: &WorldMoments, mut sound: Option<&mut SceneSound>, eyes: &[View], before: u64) -> u64 {
        self.live = match &mut sound {
            Some(sound) => sound.drive(ctx, Arc::make_mut(&mut world.objects), moments),
            None => false,
        };
        let mut stepped = false;
        for moment in moments.iter() {
            world.step(moment, eyes);
            // Without time no step was made: the events are still those of
            // the last one, and were heard.
            if moment.dt > 0.0 {
                stepped = true;
                if let Some(sound) = &mut sound {
                    sound.hear(world.sim.effects.started.events());
                }
            }
        }
        let after = world.revision();
        if stepped {
            self.moves = Some(after != before || world.objects.moves() || world.sim.effects.moves());
        }
        after
    }

    /// The views the world is stepped for: `view` of the pane at `index`, then
    /// what the tab's other panes on screen showed last.
    fn eyes(&self, index: usize, view: View, app_frame: u64) -> Vec<View> {
        let others = self.panes.iter().enumerate().filter(|(other, pane)| *other != index && pane.seen.drawn() + 1 >= app_frame);
        std::iter::once(view).chain(others.filter_map(|(_, pane)| Some(pane.input.as_ref()?.view))).collect()
    }

    /// While something moves by itself, ask for the next frame at the page's
    /// pace. Whether it did.
    fn go_on(&self, ctx: &egui::Context, wanted: Pace, moments: &WorldMoments) -> bool {
        let goes_on = self.live || (!moments.still && self.moves != Some(false));
        if goes_on {
            let soon = match wanted {
                Pace::Decoration | Pace::Sound | Pace::Waiting if self.live => Pace::Moving,
                Pace::Moving | Pace::MovingLevel | Pace::Decoration | Pace::Sound | Pace::Waiting => wanted,
            };
            pace::pace(ctx, soon);
        }
        goes_on
    }

    fn show_hud(
        &mut self, ui: &egui::Ui, host: &Host, index: usize, pane: &Pane, scene: Arc<HudScene>, [whole, clip]: [egui::Rect; 2],
    ) -> PanePicture {
        let view = &mut self.panes[index];
        view.problem = None;
        if view.device != host.generation() {
            // Nothing of it is on this one.
            view.device = host.generation();
            view.hud = None;
        }
        let id = view.id();
        let seen = Arc::clone(view.hud.get_or_insert_with(Arc::default));
        let before = lock(&seen).clone();
        if let Some((at, broken)) = &before.broken {
            let same = Arc::ptr_eq(broken, &scene);
            if same || at.elapsed() < BROKEN_HUD_RESTS {
                if !same {
                    pace::pace(ui.ctx(), Pace::Waiting);
                }
                return before.picture();
            }
        }
        let whole = on_pixels(whole, pane.pixels_per_point);
        let clip = on_pixels(clip, pane.pixels_per_point).intersect(whole);
        if clip.is_positive() {
            let picture = HudPicture {
                view: id,
                owner: self.claim.owner(),
                scene,
                format: host.target_format(),
                whole,
                clip,
                app_frame: host.app_frame(),
                seen,
            };
            ui.painter().add(egui_wgpu::Callback::new_paint_callback(whole, picture));
            if !before.prepared || before.pending || before.broken.is_some() {
                pace::pace(ui.ctx(), Pace::Moving);
            }
        }
        before.picture()
    }

    /// Paint what the pane has (a load without an old world to draw).
    pub(in crate::app) fn hold(&mut self, ui: &mut egui::Ui, pane: &Pane) -> PanePicture {
        let Some(host) = host(ui.ctx()) else { return PanePicture::None };
        let Some(index) = self.index(pane.id) else { return PanePicture::None };
        if !ui.is_rect_visible(pane.rect) || pace::window_hidden(ui.ctx()) {
            return self.picture(&host, index).0;
        }
        self.on_screen(&host, index);
        if let Some(why) = host.failure() {
            self.panes[index].fail(None, why);
            return PanePicture::None;
        }
        match self.paint_kept(ui, &host, index, pane) {
            PanePicture::None => PanePicture::None,
            PanePicture::Held | PanePicture::Current => PanePicture::Held,
        }
    }

    fn on_screen(&mut self, host: &Host, index: usize) {
        let view = &self.panes[index];
        host.note_drawn(&view.seen);
        self.last = Some(view.id());
    }

    /// What stands in the pane before this frame is drawn, and whose picture
    /// that is.
    fn picture(&self, host: &Host, index: usize) -> (PanePicture, Option<ViewId>) {
        let view = &self.panes[index];
        let (own, lent) = (view.id(), view.loan.map(|loan| loan.from));
        let has = |id: ViewId| host.with_viewport(|viewport| viewport.has_picture(id)) == Some(true);
        if has(own) {
            let told = view.told();
            let current = told.shown && told.world.is_some() && told.world == self.present.map(|present| present.world);
            (if current { PanePicture::Current } else { PanePicture::Held }, Some(own))
        } else if let Some(lent) = lent.filter(|lent| has(*lent)) {
            (PanePicture::Held, Some(lent))
        } else {
            (PanePicture::None, None)
        }
    }

    fn note_picture(&mut self, picture: PanePicture) {
        if picture == PanePicture::Current
            && let Some(present) = &mut self.present
        {
            present.shown = true;
        }
    }

    /// The picture the pane has, its own or a lent one, and nothing drawn.
    fn paint_kept(&mut self, ui: &egui::Ui, host: &Host, index: usize, pane: &Pane) -> PanePicture {
        let (picture, from) = self.picture(host, index);
        self.note_picture(picture);
        if let Some(from) = from {
            ui.painter().add(egui_wgpu::Callback::new_paint_callback(pane.rect, KeptPicture(from)));
        }
        picture
    }

    fn paint_lent(&self, ui: &egui::Ui, host: &Host, index: usize, pane: &Pane) {
        if let (PanePicture::Held, Some(from)) = self.picture(host, index)
            && from != pane.id
        {
            ui.painter().add(egui_wgpu::Callback::new_paint_callback(pane.rect, KeptPicture(from)));
        }
    }

    /// Another world in all panes of the tab, or the same one loaded again.
    pub(in crate::app) fn restart(&mut self, world: &RenderWorld) {
        self.wall_second = None;
        self.present = Some(Present { world: world.id, shown: false });
        self.stepped = None;
        self.observed_revision = world.revision();
        self.edit_serial = 0;
        self.moves = None;
        self.live = false;
        self.broken = None;
        for view in &mut self.panes {
            view.retire_packet();
            if let Some(state) = &mut view.state {
                state.restart(world);
            }
            // They name instances of the world before.
            view.frame = None;
            view.warm = None;
            view.input = None;
            view.problem = None;
        }
    }

    /// The present world (last `restart`, or the first `show`) has shown a
    /// whole picture in some pane. From then on sound can be published.
    pub(in crate::app) fn world_shown(&self) -> bool {
        self.present.is_some_and(|present| present.shown)
    }

    /// Called before any pane draws, when the preceding app frame's entire
    /// layout and its renderer reports are available.
    pub(in crate::app::model_preview) fn world_adoption(&self, app_frame: u64, device: u64, salt: &'static str, world: WorldId) -> WorldAdoption {
        WorldAdoption::of_panes(self.panes.iter().filter(|pane| pane.was_visible(app_frame, salt)).map(|pane| {
            if pane.device != device {
                return WorldAdoption::Waiting;
            }
            self.report(pane.id(), |report| WorldAdoption::of_report(report, world)).unwrap_or(WorldAdoption::Waiting)
        }))
    }

    /// The pane's report (gate, problem, stats, labels), as its last frame
    /// left it. `None`: no such pane, or nothing was drawn in it yet.
    pub(in crate::app) fn report<R>(&self, pane: ViewId, f: impl FnOnce(&ViewReport) -> R) -> Option<R> {
        let view = self.view(pane)?;
        match (&view.problem, &view.hud, &view.state) {
            (Some(report), _, _) => Some(f(report)),
            (None, Some(seen), _) => {
                let mut report = ViewReport::default();
                report.problem.clone_from(&lock(seen).problem);
                Some(f(&report))
            }
            (None, None, Some(state)) => Some(state.feedback.read(f)),
            (None, None, None) => None,
        }
    }

    /// The report where the renderer writes it, for a frame's label requests.
    pub(in crate::app) fn feedback(&self, pane: ViewId) -> Option<&Arc<ViewFeedback>> {
        self.view(pane)?.state.as_ref().map(|state| &state.feedback)
    }

    /// Starts a still of what the pane shows, with its view state (exposure,
    /// fades) and last input. `None`: nothing was drawn yet.
    /// `Baboon::update_previews` advances it once per app frame.
    pub(in crate::app) fn snapshot(&self, pane: ViewId, world: &RenderWorld, request: SnapshotRequest) -> Option<Snapshot> {
        let view = self.view(pane)?;
        let host = self.renderer.upgrade()?;
        let told = view.told();
        if view.device != host.generation() || view.problem.is_some() || told.world != Some(world.id) || !told.shown || told.fatal || told.no_memory {
            return None;
        }
        let hdr = view.frame.as_ref()?.stages.hdr;
        let caps = host.with_viewport(|viewport| viewport.snapshot_caps(hdr))?;
        Some(Snapshot::start(world, view.state.as_ref()?, view.input.as_ref()?, request, &caps))
    }

    pub(in crate::app::model_preview) fn device_of(&self, pane: ViewId) -> Option<u64> {
        self.view(pane).map(|view| view.device)
    }

    /// The frame this pane drew last: what picking, the strip and the cards
    /// read (visible instances, the camera's cluster, `outside`).
    pub(in crate::app) fn frame(&self, pane: ViewId) -> Option<&Arc<ViewFrame>> {
        self.view(pane)?.frame.as_ref()
    }

    /// The pane drawn last, for cards that show "the" view.
    pub(in crate::app) fn last_pane(&self) -> Option<ViewId> {
        self.last.filter(|last| self.index(*last).is_some())
    }

    /// All panes on screen show a whole picture of the present world and
    /// nothing is pending. For tests and shots.
    #[cfg(test)]
    pub(in crate::app) fn settled(&self) -> bool {
        let present = self.present.map(|present| present.world);
        let whole = |view: &PaneView| {
            view.problem.is_none()
                && match &view.hud {
                    Some(seen) => {
                        let seen = lock(seen);
                        seen.prepared && !seen.pending && seen.problem.is_none()
                    }
                    None => {
                        let told = view.told();
                        told.world.is_some() && told.world == present && told.shown && !told.wants_frame
                    }
                }
        };
        let mut on_screen = self.panes.iter().filter(|view| view.asked == self.asked).peekable();
        on_screen.peek().is_some() && on_screen.all(whole)
    }
}

/// A pane's size in pixels, held while the pane is dragged to another.
#[derive(Clone, Copy, Default)]
struct HeldSize {
    size: [u32; 2],
    wanted: [u32; 2],
    /// When `wanted` first differed from `size`, and when it last changed.
    since: f64,
    changed: f64,
}

impl HeldSize {
    /// The size to draw at when the pane has `wanted`. `at_once`: the pane was
    /// not on screen, so nobody drags it.
    fn follow(&mut self, wanted: [u32; 2], now: f64, at_once: bool) -> [u32; 2] {
        if at_once || self.size == [0; 2] {
            self.size = wanted;
        }
        if wanted != self.wanted {
            if self.wanted == self.size {
                self.since = now;
            }
            self.wanted = wanted;
            self.changed = now;
        }
        if now - self.changed + TIMER_SLACK >= SIZE_RESTS || now - self.since + TIMER_SLACK >= SIZE_HELD {
            self.size = wanted;
        }
        self.size
    }
}

/// `rect` with its edges on whole pixels, rounded as egui rounds a callback's
/// viewport.
fn on_pixels(rect: egui::Rect, pixels_per_point: f32) -> egui::Rect {
    let snap = |at: egui::Pos2| egui::pos2((at.x * pixels_per_point).round() / pixels_per_point, (at.y * pixels_per_point).round() / pixels_per_point);
    egui::Rect::from_min_max(snap(rect.min), snap(rect.max))
}

fn in_pixels(rect: egui::Rect, pixels_per_point: f32) -> Pixels {
    [rect.min.x, rect.min.y, rect.width(), rect.height()].map(|side| (side * pixels_per_point).round())
}

/// A frame of a world: drawn into its view's own targets, then copied into
/// egui's pass.
struct WorldPicture {
    view: ViewId,
    packet: Arc<Mutex<Option<FramePacket>>>,
}

impl WorldPicture {
    fn take_packet(&self) -> Option<FramePacket> {
        lock(&self.packet).take()
    }
}

impl CallbackTrait for WorldPicture {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _screen: &ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        // Paint only needs the view ID. Other references to this callback
        // must not keep the world's copy-on-write tables alive after prepare.
        if let Some(packet) = self.take_packet()
            && let Some(viewport) = resources.get_mut::<ViewportResources>()
        {
            viewport.prepare(&packet, encoder);
        }
        Vec::new()
    }

    fn paint(&self, _info: PaintCallbackInfo, render_pass: &mut wgpu::RenderPass<'static>, resources: &CallbackResources) {
        if let Some(viewport) = resources.get::<ViewportResources>() {
            viewport.paint(self.view, render_pass);
        }
    }
}

/// The picture a view has, as it is.
struct KeptPicture(ViewId);

impl CallbackTrait for KeptPicture {
    fn paint(&self, _info: PaintCallbackInfo, render_pass: &mut wgpu::RenderPass<'static>, resources: &CallbackResources) {
        if let Some(viewport) = resources.get::<ViewportResources>() {
            viewport.paint(self.0, render_pass);
        }
    }
}

/// How a HUD's last frame came out: written while it is prepared, read by the
/// next [`ViewHost::show`].
#[derive(Clone, Default)]
struct HudSeen {
    prepared: bool,
    /// Pipelines were still being made, so the frame was not shown.
    pending: bool,
    /// Some frame drew every quad.
    ever_whole: bool,
    /// What was left out, and why.
    problem: Option<ViewProblem>,
    /// When preparing it panicked, and the scene it did on.
    broken: Option<(Instant, Arc<HudScene>)>,
}

impl HudSeen {
    /// A HUD waits for nothing it does not share with every other, so its
    /// first frame counts as whole until it turns out not to be.
    fn picture(&self) -> PanePicture {
        if self.broken.is_some() {
            PanePicture::None
        } else if !self.prepared || !self.pending {
            PanePicture::Current
        } else if self.ever_whole {
            PanePicture::Held
        } else {
            PanePicture::None
        }
    }
}

/// One frame of a HUD.
struct HudPicture {
    view: ViewId,
    owner: OwnerId,
    scene: Arc<HudScene>,
    /// The window's format.
    format: wgpu::TextureFormat,
    /// The whole screen, in points: past the window's edges when zoomed in.
    whole: egui::Rect,
    /// The part of it in view, in points.
    clip: egui::Rect,
    app_frame: u64,
    seen: Arc<Mutex<HudSeen>>,
}

impl CallbackTrait for HudPicture {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(viewport) = resources.get_mut::<ViewportResources>() else { return Vec::new() };
        let frame = HudFrame {
            view: self.view,
            scene: &self.scene,
            whole: in_pixels(self.whole, screen.pixels_per_point),
            clip: in_pixels(self.clip, screen.pixels_per_point),
            target: screen.size_in_pixels,
            format: self.format,
            frame: self.app_frame,
            owner: Some(self.owner),
        };
        let notes = match catch_unwind(AssertUnwindSafe(|| viewport.prepare_hud(&frame))) {
            Ok(notes) => notes,
            Err(panic) => {
                let mut seen = lock(&self.seen);
                *seen = HudSeen {
                    prepared: true,
                    problem: Some(ViewProblem::Fatal(panic_detail(&*panic).to_owned())),
                    broken: Some((Instant::now(), Arc::clone(&self.scene))),
                    ..HudSeen::default()
                };
                return Vec::new();
            }
        };
        for note in notes {
            eprintln!("hud preview: {note}");
        }
        if let Some(report) = viewport.hud_view_report(self.view, self.app_frame) {
            let whole = report.ready();
            let mut seen = lock(&self.seen);
            *seen = HudSeen {
                prepared: true,
                pending: report.pending,
                ever_whole: seen.ever_whole || whole,
                problem: (!report.errors.is_empty()).then(|| ViewProblem::Partial(report.errors.join("; "))),
                broken: None,
            };
        }
        Vec::new()
    }

    fn paint(&self, _info: PaintCallbackInfo, render_pass: &mut wgpu::RenderPass<'static>, resources: &CallbackResources) {
        if let Some(viewport) = resources.get::<ViewportResources>()
            && lock(&self.seen).broken.is_none()
        {
            viewport.paint_hud(self.view, render_pass);
        }
    }
}

/// Pointer to ray, world to screen, for either camera, orthographic too: made
/// from the drawn [`View`].
#[derive(Clone, Copy)]
pub(in crate::app) struct Eye<'a> {
    pub(in crate::app) view: &'a View,
    pub(in crate::app) pane: Pane,
}

impl Eye<'_> {
    /// Where `point` is on screen. `None` behind the camera.
    pub(in crate::app) fn project(&self, point: [f32; 3]) -> Option<egui::Pos2> {
        let [x, y, _, w] = self.view.clip(point);
        if w <= 1e-6 {
            return None;
        }
        let rect = self.pane.rect;
        Some(egui::pos2(rect.min.x + (x / w * 0.5 + 0.5) * rect.width(), rect.min.y + (0.5 - y / w * 0.5) * rect.height()))
    }

    /// Origin and unit direction, world space.
    pub(in crate::app) fn ray(&self, at: egui::Pos2) -> ([f32; 3], [f32; 3]) {
        let (view, rect) = (self.view, self.pane.rect);
        // From the picture's lower left corner, 0 to 1.
        let across = (at.x - rect.min.x) / rect.width().max(f32::MIN_POSITIVE);
        let up = (rect.max.y - at.y) / rect.height().max(f32::MIN_POSITIVE);
        if self.orthographic() {
            // The eye stands far off, too far for the digits of an `f32`:
            // start on the near plane instead, where depth is 1.
            let near = invert(&view.view_projection()).map(|world| mat_vec(&world, [2.0 * across - 1.0, 2.0 * up - 1.0, 1.0, 1.0]));
            let origin = near.map_or(view.position, |[x, y, z, w]| [x / w, y / w, z / w]);
            return (origin, view.forward);
        }
        let [width, height] = view.size.map(|side| side.max(1) as f32);
        let [x, y, z, _] = mat_vec(&view.relative_world(), [across * width, up * height, 0.5, 1.0]);
        // The point is homogeneous: which way it lies is its sign.
        let sign = if dot([x, y, z], view.forward) < 0.0 { -1.0 } else { 1.0 };
        let length = dot([x, y, z], [x, y, z]).sqrt().max(f32::MIN_POSITIVE) * sign;
        (view.position, [x / length, y / length, z / length])
    }

    /// World units one point on screen covers at `point`.
    pub(in crate::app) fn world_per_point(&self, point: [f32; 3]) -> f32 {
        let matrix = self.view.view_projection();
        let w = mat_vec(&matrix, [point[0], point[1], point[2], 1.0])[3].max(0.05);
        // Clip y per world unit up the picture. What the row has along the
        // view belongs to a shifted lens.
        let [x, y, z, _] = mat_row(&matrix, 1);
        let along = dot([x, y, z], self.view.forward);
        let up: [f32; 3] = std::array::from_fn(|axis| [x, y, z][axis] - along * self.view.forward[axis]);
        2.0 * w / (dot(up, up).sqrt() * self.pane.rect.height()).max(f32::MIN_POSITIVE)
    }

    fn orthographic(&self) -> bool {
        let [x, y, z, _] = mat_row(&self.view.projection, 3);
        [x, y, z] == [0.0; 3]
    }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[cfg(test)]
mod tests {
    use blam_render::render::render_layer_filter::LevelLayers;
    use blam_render::render::render_scene::Scene;
    use blam_sim::camera::orbiting_camera::OrbitProjection;

    use super::*;

    #[test]
    fn a_pane_lies_on_whole_pixels_at_every_scale() {
        for per_point in [1.0, 1.25, 1.5] {
            let rect = on_pixels(egui::Rect::from_min_max(egui::pos2(10.3, 21.7), egui::pos2(411.1, 300.9)), per_point);
            for edge in [rect.min.x, rect.min.y, rect.max.x, rect.max.y] {
                let pixels = edge * per_point;
                assert!((pixels - pixels.round()).abs() < 1e-3, "{per_point}: {pixels}");
            }
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(per_point);
            let mut pane = None;
            // The scale is taken over by the pass after the one it was set in.
            for _ in 0..2 {
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| pane = Some(ViewHost::default().pane(ui, rect, "level")));
                output.textures_delta.clear();
            }
            let pane = pane.expect("a pane");
            assert_eq!(pane.pixels_per_point, per_point);
            assert_eq!(pane.size, [rect.width(), rect.height()].map(|side| (side * per_point).round() as u32));
        }
    }

    #[test]
    fn a_dragged_pane_keeps_its_size_for_a_moment() {
        let mut size = HeldSize::default();
        assert_eq!(size.follow([400, 300], 1.0, false), [400, 300], "the first one at once");
        assert_eq!(size.follow([410, 300], 5.0, false), [400, 300]);
        assert_eq!(size.follow([410, 300], 5.05, false), [400, 300]);
        assert_eq!(size.follow([410, 300], 5.1, false), [410, 300], "at rest");
        // Dragged without a rest: never older than a quarter second.
        for step in 0..5 {
            assert_eq!(size.follow([420 + step, 300], 6.0 + f64::from(step) * 0.05, false), [410, 300]);
        }
        assert_eq!(size.follow([430, 300], 6.25, false), [430, 300]);
        assert_eq!(size.follow([800, 600], 7.0, true), [800, 600], "it was not on screen");
    }

    fn name(scope: &str) -> PaneName {
        PaneName { window: egui::ViewportId::ROOT, scope: egui::Id::unique(scope), salt: "level" }
    }

    /// One app frame in which the page asks for `scopes`.
    fn ask(views: &mut ViewHost, app_frame: u64, scopes: &[&str]) -> Vec<ViewId> {
        let asked = scopes.iter().map(|scope| {
            let index = views.place(name(scope), app_frame);
            views.panes[index].asked = app_frame;
            views.asked = app_frame;
            views.panes[index].id()
        });
        asked.collect()
    }

    #[test]
    fn a_moved_pane_keeps_its_view() {
        let mut views = ViewHost::default();
        let first = ask(&mut views, 1, &["left"])[0];
        assert_eq!(ask(&mut views, 2, &["left"]), [first]);
        // Moved: in the frame it happens nobody knows yet, in the next the
        // view is the old one.
        let new = ask(&mut views, 3, &["right"])[0];
        assert_ne!(new, first);
        assert_eq!(views.panes[1].loan.map(|loan| loan.from), Some(first));
        assert_eq!(ask(&mut views, 4, &["right"]), [first]);
        assert_eq!(views.panes.len(), 1);
        // Hidden for a while, then shown elsewhere.
        assert_eq!(ask(&mut views, 20, &["left"]), [first]);
    }

    /// The control of the one above: both stay on screen, so there are two.
    #[test]
    fn a_split_tab_has_two_views() {
        let mut views = ViewHost::default();
        let first = ask(&mut views, 1, &["left"])[0];
        let both = ask(&mut views, 2, &["left", "right"]);
        assert_eq!(both[0], first);
        assert_ne!(both[1], first);
        assert_eq!(ask(&mut views, 3, &["right", "left"]), [both[1], first]);
        assert_eq!(ask(&mut views, 4, &["left"]), [first]);
    }

    fn queue_world(pane: &mut PaneView, owner: OwnerId, world: &RenderWorld) -> WorldPicture {
        let input = ViewInput {
            view: an_orbit(0.0),
            layers: LevelLayers::ALL_ON,
            color: None,
            all_clusters: false,
            app_frame: 1,
            overlay: Arc::default(),
            labels: None,
            hidden: Arc::default(),
            only: None,
            studio: None,
        };
        let caps = GraphCaps {
            backend: wgpu::Backend::Metal,
            hdr: wgpu::TextureFormat::Rgba16Float,
            depth: wgpu::TextureFormat::Depth32Float,
            size: input.view.size,
            unorm16: false,
            packed_hdr: false,
            transient: false,
            view_formats: false,
            uniform_limit: 65536,
            max_volume: 2048,
        };
        let mut state = ViewState::new(pane.id(), owner, world);
        pane.frame = Some(world.view_frame(&mut state, &input, &caps));
        pane.state = Some(state);
        pane.input = Some(input);
        pane.queue(world, false).expect("a queued callback")
    }

    #[test]
    fn repeated_passes_share_a_pending_packet_and_prepare_releases_it() {
        let mut world = RenderWorld::of_scene(None, Scene::default());
        let mut pane = PaneView::new(name("left"), None);
        let callback = queue_world(&mut pane, OwnerId(1), &world);
        let repeated = pane.queue(&world, true).expect("a repeated callback");
        assert_eq!(Arc::strong_count(&world.objects), 2, "one snapshot across both passes");

        // The discarded pass never prepares, but the final pass still can.
        drop(callback);
        drop(repeated.take_packet().expect("prepare receives the packet"));
        assert!(repeated.take_packet().is_none());
        assert_eq!(Arc::strong_count(&world.objects), 1, "the callback can still paint");
        let table = Arc::as_ptr(&world.objects);
        assert!(std::ptr::eq(Arc::make_mut(&mut world.objects), table), "the next step can reuse the object table");

        let unpainted = pane.queue(&world, true).expect("a fresh packet");
        drop(unpainted);
        assert_eq!(Arc::strong_count(&world.objects), 1, "the pane does not own discarded shapes");
    }

    #[test]
    fn restarting_or_closing_a_tab_retires_pending_packets_in_both_panes() {
        let mut views = ViewHost::default();
        ask(&mut views, 1, &["visible", "hidden"]);
        views.panes[0].seen.note_drawn(1);
        let old = RenderWorld::of_scene(None, Scene::default());
        let new = RenderWorld::of_scene(None, Scene::default());
        let owner = views.owner();
        let left = queue_world(&mut views.panes[0], owner, &old);
        let right = queue_world(&mut views.panes[1], owner, &old);
        views.restart(&new);
        assert!(left.take_packet().is_none() && right.take_packet().is_none());
        assert_eq!(Arc::strong_count(&old.objects), 1);
        assert!(views.panes.iter().all(|pane| pane.frame.is_none() && pane.input.is_none()));

        let callback = queue_world(&mut views.panes[0], owner, &new);
        drop(views);
        assert!(callback.take_packet().is_none());
        assert_eq!(Arc::strong_count(&new.objects), 1);
    }

    #[test]
    fn a_zone_needs_both_visible_panes_even_when_their_sizes_differ() {
        let mut views = ViewHost::default();
        ask(&mut views, 1, &["large", "small"]);
        let world = WorldId::next();
        let old = WorldId::next();
        let report = |world, shown, problem| {
            let mut report = ViewReport::default();
            report.world = Some(world);
            report.gate.shown = shown;
            report.problem = problem;
            Some(report)
        };
        for (pane, size) in views.panes.iter_mut().zip([[1600, 900], [640, 480]]) {
            pane.size.follow(size, 0.0, true);
            pane.seen.note_drawn(1);
        }
        views.panes[0].problem = report(world, true, None);
        views.panes[1].problem = report(old, true, Some(ViewProblem::Fatal("old world".to_owned())));
        assert_eq!(views.world_adoption(2, 0, "level", world), WorldAdoption::Waiting);

        let failure = "small pane could not draw";
        views.panes[1].problem = report(world, false, Some(ViewProblem::Fatal(failure.to_owned())));
        assert_eq!(views.world_adoption(2, 0, "level", world), WorldAdoption::Refused(failure.to_owned()));

        views.panes[1].problem = report(world, true, Some(ViewProblem::Partial("one optional draw".to_owned())));
        assert_eq!(views.world_adoption(2, 0, "level", world), WorldAdoption::Ready);
        assert_eq!(views.world_adoption(2, 1, "level", world), WorldAdoption::Waiting, "reports are from the lost device");

        views.panes[1].problem = report(world, false, Some(ViewProblem::OutOfMemory("targets".to_owned())));
        views.panes[0].seen.note_drawn(2);
        assert_eq!(views.world_adoption(3, 0, "level", world), WorldAdoption::Ready, "the small pane is now hidden");
        assert_eq!(views.world_adoption(4, 0, "level", world), WorldAdoption::Waiting, "no pane is on screen");
    }

    fn an_orbit(perspective: f32) -> View {
        let camera = OrbitProjection {
            center: [1.0, -2.0, 0.5],
            scale: 1.7,
            yaw: 0.6,
            pitch: -0.3,
            clip_scale: [0.4, 0.7],
            clip_offset: [0.0; 2],
            depth_scale: 0.02,
            depth_map: [-0.4, 0.45],
            perspective,
        };
        View::of_orbit(&camera, [640, 480])
    }

    /// The ray through where a point is drawn passes the point, and a step of
    /// one screen point there is as long as it says.
    #[test]
    fn a_ray_goes_back_through_the_projected_point() {
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 40.0), egui::vec2(320.0, 240.0));
        let pane = Pane { id: ViewId(1), rect, size: [640, 480], pixels_per_point: 2.0 };
        for perspective in [0.08, 0.0] {
            let view = an_orbit(perspective);
            let eye = Eye { view: &view, pane };
            for point in [[1.0, -2.0, 0.5], [1.4, -1.8, 0.7], [0.3, -2.6, 0.1]] {
                let at = eye.project(point).expect("before the camera");
                let (origin, direction) = eye.ray(at);
                assert!((dot(direction, direction) - 1.0).abs() < 1e-4);
                assert!(dot(direction, view.forward) > 0.0);
                let to: [f32; 3] = std::array::from_fn(|axis| point[axis] - origin[axis]);
                let along = dot(to, direction);
                let miss: [f32; 3] = std::array::from_fn(|axis| to[axis] - along * direction[axis]);
                assert!(along > 0.0 && dot(miss, miss).sqrt() < 2e-3, "{perspective}: {point:?} missed by {miss:?}");

                // One screen point lower, as far from the camera.
                let (origin, direction) = eye.ray(at + egui::vec2(0.0, 1.0));
                let to: [f32; 3] = std::array::from_fn(|axis| point[axis] - origin[axis]);
                let along = dot(to, view.forward) / dot(direction, view.forward);
                let step: [f32; 3] = std::array::from_fn(|axis| along * direction[axis] - to[axis]);
                let (step, said) = (dot(step, step).sqrt(), eye.world_per_point(point));
                assert!((step - said).abs() < said * 0.05, "{perspective}: {step} for {said}");
            }
        }
        let view = an_orbit(0.08);
        let behind: [f32; 3] = std::array::from_fn(|axis| view.position[axis] - view.forward[axis]);
        assert_eq!(Eye { view: &view, pane }.project(behind), None);
    }
}
