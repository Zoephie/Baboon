//! The app's thumbnails: one store for every place that shows a small picture
//! of a tag, the two libraries, the folder grids, the bitmap hovers, the
//! shader rows and the reference boxes. It decides what is decoded next, on
//! its own worker threads, and what is kept, by the bytes the pictures take on
//! the graphics card. How a picture is made is its kind's affair: bitmaps in
//! `bitmap_browser`, models in `model_browser`.
//!
//! Thumbnails show tags as they are saved. A picture belongs to a tag of one
//! kit ([`TagKey`]), so the same path in two games is two pictures.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::collections::hash_map::Entry as Slot;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use blam_sim::tag_files::TagKit;
use blam_sim::tag_files::runtime_tag::RuntimeTags;
use blam_tags::{
    OpenTags, StoreId, TagInstances, TagInstancesPolicy, TagKey, TagLoadError, TagReadList, TagStore, TagVersion,
};

use super::bitmap_browser::bitmap_picture;
use super::model_browser::model_picture;
use crate::app::documents::changes::ChangeBatch;
use crate::app::shell::worker::{spawn_background, spawn_pass};
use crate::app::ui_kit::pace;

/// A decoded thumbnail: the engine's.
pub(in crate::app) use blam_tags::bitmap::level::ThumbnailImage;

/// 64 MB of pixels over all kits. What this pass drew is never evicted; a library not drawn for a minute gives everything back.
pub(in crate::app) const THUMBNAIL_BYTES: usize = 64 << 20;

/// What eviction goes down to: lower than the budget, so a scroll past it
/// evicts now and then rather than for every picture that lands.
const KEPT_AFTER_EVICTION: usize = THUMBNAIL_BYTES / 8 * 7;

/// Decodes of rows on screen that run at once. A fast scroll wants a hundred
/// new pictures in a frame; four keep them coming without a hundred threads
/// reading off one disk.
const WORKERS: usize = 4;

/// Rows scrolled past before their decode began that are still worth one.
/// The oldest beyond this many are forgotten, and asked for again if the user
/// scrolls back.
const SCROLLED_PAST: usize = 128;

/// How long a picture that nothing draws is kept.
const HIDDEN_FOR: Duration = Duration::from_secs(60);

/// How often the store looks for such pictures.
const SWEEP_EVERY: Duration = Duration::from_secs(5);

/// What one model's decode may keep of the tags it reads, until it is done.
const KEPT_BY_ONE_DECODE: usize = 256 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum ThumbnailKind {
    Bitmap,
    Model,
}

/// The one thumbnail store: libraries, folder grids, hovers, shader rows, reference boxes. `Baboon::thumbnails`; `Clone` is one count, any thread may ask.
#[derive(Clone)]
pub(in crate::app) struct Thumbnails(Arc<Shared>);

pub(in crate::app) enum ThumbnailState {
    Ready(egui::TextureHandle),
    Loading,
    /// The tag has no picture to show: no pixels, no geometry, a format
    /// nothing reads. It is done, not loading, and tried again only when the
    /// tag changes.
    Failed,
}

impl ThumbnailState {
    /// The picture, if there is one to show now.
    pub(in crate::app) fn texture(self) -> Option<egui::TextureHandle> {
        match self {
            Self::Ready(texture) => Some(texture),
            Self::Loading | Self::Failed => None,
        }
    }
}

impl Thumbnails {
    pub(in crate::app) fn new(ctx: &egui::Context) -> Self {
        Self(Arc::new(Shared { ctx: ctx.clone(), state: Mutex::new(State::new(Instant::now())) }))
    }

    /// The picture at `edge` pixels or larger; starts a decode if there is none, and gives the smaller one meanwhile. Rows on screen are decoded before rows scrolled past.
    pub(in crate::app) fn get(&self, tags: &TagKit, tag: &TagKey, kind: ThumbnailKind, edge: u32) -> ThumbnailState {
        let id = (tag.clone(), kind);
        let (answer, start) = {
            let mut state = self.0.state();
            let drawn = state.draw();
            let (answer, covered) = match state.entries.get_mut(&id) {
                Some(entry) => {
                    entry.drawn = drawn;
                    (entry.answer(), entry.covers(edge))
                }
                None => (ThumbnailState::Loading, false),
            };
            (answer, !covered && state.want(id, tags, edge, drawn))
        };
        if start {
            self.0.start(Rows::OnScreen);
        }
        answer
    }

    /// Drawing is in the app frame's pass `pass` now
    /// ([`frame_pass`](crate::app::ui_kit::frame_pass)): what is asked for from here on is on
    /// screen. Any number of calls in one pass are one.
    pub(in crate::app) fn begin_pass(&self, pass: u64) {
        let (hidden, over_budget, forgotten, holds_any) = {
            let mut state = self.0.state();
            if pass <= state.pass {
                return;
            }
            state.pass = pass;
            state.now = Instant::now();
            let forgotten = state.forget_scrolled_past();
            let hidden = state.sweep();
            let over_budget = state.evict();
            (hidden, over_budget, forgotten, !state.entries.is_empty())
        };
        // Freed with the store unlocked: a handle takes egui's lock, and a
        // request may hold the last of a closed kit.
        drop((hidden, over_budget, forgotten));
        if holds_any {
            // An idle window draws no pass that would notice the minute is up.
            self.0.ctx.request_repaint_after_for(HIDDEN_FOR, egui::ViewportId::ROOT);
        }
    }

    /// Listener 4.
    pub(in crate::app) fn changed(&self, batch: &ChangeBatch) {
        // The parts are not asked: a save says `Nothing` because the document
        // does not differ from what it wrote, and these are pictures of what
        // was there before.
        let saved: SavedVersions = batch
            .changes
            .iter()
            .filter(|change| is_saved(&change.to))
            .map(|change| (change.tag.clone(), change.to.clone()))
            .collect();
        if saved.is_empty() {
            return;
        }
        let mut state = self.0.state();
        for entry in state.entries.values_mut().filter(|entry| !entry.stale) {
            entry.stale = entry
                .reads
                .iter()
                .any(|(key, version)| saved.get(key).is_some_and(|latest| !version.same(latest)));
        }
        if !state.running.is_empty() {
            let saved = Arc::new(saved);
            for running in state.running.values_mut() {
                running.changes.push(Arc::clone(&saved));
            }
        }
    }

    pub(in crate::app) fn forget_kit(&self, store: StoreId) {
        let forgotten = {
            let mut state = self.0.state();
            // A decode that is running finds itself gone when it lands.
            state.running.retain(|(key, _), _| key.store != store);
            let waiting: Vec<Request> =
                state.waiting.extract_if(|(key, _), _| key.store == store).map(|(_, request)| request).collect();
            (state.take_entries(|(key, _), _| key.store == store), waiting)
        };
        drop(forgotten);
    }

    /// Drop pictures from the old device. Views ask for them again as they draw;
    /// requests and decodes that have not uploaded a texture yet can still land.
    pub(in crate::app) fn forget_gpu_textures(&self) {
        let pictures = self.0.state().take_entries(|_, entry| entry.texture.is_some());
        drop(pictures);
    }

    #[cfg(test)]
    fn bytes(&self) -> usize {
        self.0.state().bytes
    }
}

/// Whether `version` is a saved state of a tag, which is all a thumbnail
/// shows.
fn is_saved(version: &TagVersion) -> bool {
    match version {
        TagVersion::File(_) | TagVersion::Packed(_) | TagVersion::Missing => true,
        TagVersion::Document { .. } => false,
    }
}

/// Whose thumbnail, and which one of the tag.
type Id = (TagKey, ThumbnailKind);

/// The last saved version of each tag changed in one batch.
type SavedVersions = HashMap<TagKey, TagVersion>;

struct Shared {
    ctx: egui::Context,
    state: Mutex<State>,
}

struct State {
    /// Made, or tried and failed.
    entries: HashMap<Id, Entry>,
    /// Asked for, and no worker has it yet.
    waiting: HashMap<Id, Request>,
    /// On a worker now.
    running: HashMap<Id, Running>,
    /// Of all pictures in `entries`.
    bytes: usize,
    /// Counts what is asked for, so that "least recently drawn" has one
    /// answer, and numbers the decodes.
    clock: u64,
    pass: u64,
    /// When `pass` began.
    now: Instant,
    swept: Instant,
    /// Threads that decode rows on screen.
    workers: usize,
    /// Whether the one thread that decodes rows scrolled past is there.
    scrolled_past: bool,
    #[cfg(test)]
    held: bool,
}

/// When a view last asked for a thumbnail.
#[derive(Clone, Copy)]
struct Drawn {
    pass: u64,
    order: u64,
    at: Instant,
}

impl Drawn {
    /// Whether it was drawn in pass `pass`, the latest, or in the one before:
    /// a pass that has just begun has drawn nothing yet.
    fn on_screen(self, pass: u64) -> bool {
        self.pass.saturating_add(1) >= pass
    }
}

struct Entry {
    /// `None`: it could not be made.
    texture: Option<egui::TextureHandle>,
    bytes: usize,
    /// The largest size it will do for: the one it was decoded for, or any
    /// for a tag that has no larger picture.
    edge: u32,
    /// The tags it was made from, at the versions read.
    reads: TagReadList,
    /// One of them has changed since: decoded again when next drawn.
    stale: bool,
    drawn: Drawn,
}

impl Entry {
    fn answer(&self) -> ThumbnailState {
        match &self.texture {
            Some(texture) => ThumbnailState::Ready(texture.clone()),
            None if self.stale => ThumbnailState::Loading,
            None => ThumbnailState::Failed,
        }
    }

    fn covers(&self, edge: u32) -> bool {
        !self.stale && self.edge >= edge
    }
}

struct Request {
    kit: TagKit,
    edge: u32,
    drawn: Drawn,
}

struct Running {
    /// Which decode it is: one that was forgotten may still run when another
    /// of the same tag starts.
    number: u64,
    drawn: Drawn,
    /// What changed since it started, which it may or may not have seen.
    changes: Vec<Arc<SavedVersions>>,
}

/// Which rows a worker decodes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rows {
    OnScreen,
    ScrolledPast,
}

/// One decode.
struct Job {
    id: Id,
    number: u64,
    kit: TagKit,
    edge: u32,
}

/// How a decode ended.
enum Decoded {
    Picture(egui::ColorImage),
    /// The tag was written while it was read. The change is on its way here
    /// and asks for it again; until then there is nothing new to show.
    Overtaken,
    Failed,
}

impl Shared {
    /// A panic under the lock leaves counts and handles that are still right.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Start a worker for `rows`. It holds the store weakly, and so ends with
    /// it.
    fn start(self: &Arc<Self>, rows: Rows) {
        let shared = Arc::downgrade(self);
        match rows {
            Rows::OnScreen => {
                spawn_background("decoding thumbnails", move || work(&shared, rows, &AtomicBool::new(false)));
            }
            Rows::ScrolledPast => {
                spawn_pass("decoding thumbnails scrolled past", Arc::default(), move |stop| work(&shared, rows, stop));
            }
        }
    }

    /// The next decode for a worker of `rows`, or `None` when it is to end.
    fn next(self: &Arc<Self>, rows: Rows, stop: bool) -> Option<Job> {
        let (job, start) = {
            let mut state = self.state();
            let job = if stop { None } else { state.take(rows) };
            let start = job.is_none() && state.leave(rows);
            (job, start)
        };
        if start {
            self.start(Rows::ScrolledPast);
        }
        job
    }

    /// Put away what decode `number` of `id`, asked for at `edge`, came to.
    fn land(&self, id: Id, number: u64, edge: u32, decoded: Decoded, reads: TagReadList) {
        // Reject obsolete results before egui sees the pixels. Validation,
        // allocation, and publication share the device-loss lock.
        let mut state = self.state();
        let Some(drawn) = state.finish(&id, number, matches!(decoded, Decoded::Overtaken), &reads) else {
            drop(state);
            pace::answer(&self.ctx);
            return;
        };
        let made = match decoded {
            Decoded::Picture(image) => {
                let size = image.resolution();
                let texture = self.ctx.load_texture_with_retention(
                    format!("thumbnail:{}", id.0.name),
                    image,
                    egui::TextureOptions::LINEAR,
                    egui::TextureRetention::Recreate,
                );
                Some((texture, size))
            }
            Decoded::Overtaken => unreachable!("rejected before uploading"),
            Decoded::Failed => None,
        };
        let freed = state.publish(id, drawn, edge, made, reads);
        drop(state);
        drop(freed);
        pace::answer(&self.ctx);
    }
}

impl State {
    fn new(now: Instant) -> Self {
        Self {
            entries: HashMap::new(),
            waiting: HashMap::new(),
            running: HashMap::new(),
            bytes: 0,
            clock: 0,
            pass: 0,
            now,
            swept: now,
            workers: 0,
            scrolled_past: false,
            #[cfg(test)]
            held: false,
        }
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// Something is drawn now.
    fn draw(&mut self) -> Drawn {
        Drawn { pass: self.pass, order: self.tick(), at: self.now }
    }

    /// Ask for `id` at `edge`, once. Whether a worker is to be started for it.
    fn want(&mut self, id: Id, tags: &TagKit, edge: u32, drawn: Drawn) -> bool {
        if let Some(running) = self.running.get_mut(&id) {
            running.drawn = drawn;
            return false;
        }
        match self.waiting.entry(id) {
            Slot::Occupied(mut waiting) => {
                let request = waiting.get_mut();
                request.drawn = drawn;
                request.edge = request.edge.max(edge);
                // Something was mounted since it was asked for.
                if !Arc::ptr_eq(request.kit.store().backend(), tags.store().backend()) {
                    request.kit = tags.clone();
                }
            }
            Slot::Vacant(slot) => {
                // Opening a saved-only reader can wait until the request is
                // actually picked; scrolled-past rows may never use it.
                slot.insert(Request { kit: tags.clone(), edge, drawn });
            }
        }
        #[cfg(test)]
        if self.held {
            return false;
        }
        let start = self.workers < WORKERS;
        self.workers += usize::from(start);
        start
    }

    /// The request to decode next, if it is one of `rows`: the latest pass
    /// first, and within a pass in the order drawn.
    fn take(&mut self, rows: Rows) -> Option<Job> {
        let (id, on_screen) = self
            .waiting
            .iter()
            .min_by_key(|(_, request)| (Reverse(request.drawn.pass), request.drawn.order))
            .map(|(id, request)| (id.clone(), request.drawn.on_screen(self.pass)))?;
        if on_screen != (rows == Rows::OnScreen) {
            return None;
        }
        let Request { kit, edge, drawn } = self.waiting.remove(&id)?;
        let number = self.tick();
        self.running.insert(id.clone(), Running { number, drawn, changes: Vec::new() });
        Some(Job { id, number, kit, edge })
    }

    /// A worker of `rows` ends. Whether the one for rows scrolled past is to
    /// be started: it gives way to rows on screen, and whoever decodes the
    /// last of those lets it go on.
    fn leave(&mut self, rows: Rows) -> bool {
        match rows {
            Rows::OnScreen => {
                self.workers -= 1;
                !self.waiting.is_empty() && !std::mem::replace(&mut self.scrolled_past, true)
            }
            Rows::ScrolledPast => {
                self.scrolled_past = false;
                false
            }
        }
    }

    /// Take the finished request if it still owns the result and its reads
    /// are current. Keep the previous picture on screen on a stale read.
    fn finish(&mut self, id: &Id, number: u64, overtaken: bool, reads: &TagReadList) -> Option<Drawn> {
        let running = match self.running.entry(id.clone()) {
            Slot::Occupied(running) if running.get().number == number => running.remove(),
            Slot::Occupied(_) | Slot::Vacant(_) => return None,
        };
        let stale = reads.iter().any(|(key, version)| {
            running
                .changes
                .iter()
                .rev()
                .find_map(|changes| changes.get(key))
                .is_some_and(|latest| !version.same(latest))
        });
        if stale || overtaken {
            if let Some(old) = self.entries.get_mut(id) {
                old.stale = true;
                old.drawn = running.drawn;
            }
            return None;
        }
        Some(running.drawn)
    }

    /// Publish an accepted result and return the textures to free unlocked.
    fn publish(
        &mut self,
        id: Id,
        drawn: Drawn,
        edge: u32,
        made: Option<(egui::TextureHandle, [usize; 2])>,
        reads: TagReadList,
    ) -> Vec<egui::TextureHandle> {
        let old = self.remove(&id);
        let drawn = match &old {
            Some(old) if old.drawn.order > drawn.order => old.drawn,
            Some(_) | None => drawn,
        };
        let mut freed = Vec::new();
        freed.extend(old.and_then(|old| old.texture));
        let (texture, bytes, edge) = match made {
            Some((texture, [width, height])) => {
                // Smaller than asked is all there is of it.
                let whole = width.max(height) < edge as usize;
                (Some(texture), width * height * 4, if whole { u32::MAX } else { edge })
            }
            None => (None, 0, u32::MAX),
        };
        self.bytes += bytes;
        self.entries.insert(id, Entry { texture, bytes, edge, reads, stale: false, drawn });
        freed.extend(self.evict());
        freed
    }

    fn remove(&mut self, id: &Id) -> Option<Entry> {
        let entry = self.entries.remove(id)?;
        self.bytes -= entry.bytes;
        Some(entry)
    }

    /// Take out every entry that `gone` says yes to.
    fn take_entries(&mut self, gone: impl Fn(&Id, &Entry) -> bool) -> Vec<Entry> {
        let taken: Vec<Entry> = self.entries.extract_if(|id, entry| gone(id, entry)).map(|(_, entry)| entry).collect();
        self.bytes -= taken.iter().map(|entry| entry.bytes).sum::<usize>();
        taken
    }

    /// Over the budget, drop the pictures drawn longest ago. Those on screen
    /// stay whatever they add up to: dropped, they would be decoded again at
    /// once, and the grid would never settle.
    fn evict(&mut self) -> Vec<egui::TextureHandle> {
        if self.bytes <= THUMBNAIL_BYTES {
            return Vec::new();
        }
        let mut hidden: Vec<(u64, Id)> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.bytes > 0 && !entry.drawn.on_screen(self.pass))
            .map(|(id, entry)| (entry.drawn.order, id.clone()))
            .collect();
        hidden.sort_unstable_by_key(|(order, _)| *order);
        let mut freed = Vec::new();
        for (_, id) in hidden {
            if self.bytes <= KEPT_AFTER_EVICTION {
                break;
            }
            freed.extend(self.remove(&id).and_then(|entry| entry.texture));
        }
        freed
    }

    /// Every few seconds: take out what nothing has drawn for a minute,
    /// failures too, which would otherwise add up for as long as the app runs.
    fn sweep(&mut self) -> Vec<Entry> {
        let (pass, now) = (self.pass, self.now);
        if now.saturating_duration_since(self.swept) < SWEEP_EVERY {
            return Vec::new();
        }
        self.swept = now;
        self.take_entries(|_, entry| {
            !entry.drawn.on_screen(pass) && now.saturating_duration_since(entry.drawn.at) >= HIDDEN_FOR
        })
    }

    /// Take out the oldest requests of rows scrolled past, down to
    /// [`SCROLLED_PAST`] of them.
    fn forget_scrolled_past(&mut self) -> Vec<Request> {
        if self.waiting.len() <= SCROLLED_PAST {
            return Vec::new();
        }
        let mut past: Vec<(u64, Id)> = self
            .waiting
            .iter()
            .filter(|(_, request)| !request.drawn.on_screen(self.pass))
            .map(|(id, request)| (request.drawn.order, id.clone()))
            .collect();
        past.sort_unstable_by_key(|(order, _)| *order);
        let excess = past.len().saturating_sub(SCROLLED_PAST);
        past.iter().take(excess).filter_map(|(_, id)| self.waiting.remove(id)).collect()
    }
}

/// A worker: one decode after another until none of its rows is left.
fn work(shared: &Weak<Shared>, rows: Rows, stop: &AtomicBool) {
    while let Some(shared) = shared.upgrade() {
        let Some(job) = shared.next(rows, stop.load(Ordering::Relaxed)) else { return };
        let (decoded, reads) = decode(&job);
        let Job { id, number, kit, edge } = job;
        drop(kit);
        shared.land(id, number, edge, decoded, reads);
    }
}

/// Read the tag and make its picture, with the list of what was read.
///
/// A panic is caught here, for the one tag that caused it: bitmaps and models
/// that broke their readers have shipped, and a worker lost to each would
/// leave the libraries without any.
fn decode(job: &Job) -> (Decoded, TagReadList) {
    let (key, kind) = &job.id;
    let tags = match kind {
        // A bitmap's header is a few hundred bytes and one level of it is
        // read by range, so nothing large enters the shared tables.
        ThumbnailKind::Bitmap => job.kit.saved_only().tags(),
        ThumbnailKind::Model => passing(&job.kit).tags(),
    };
    let made = catch_unwind(AssertUnwindSafe(|| match kind {
        ThumbnailKind::Bitmap => bitmap_picture(&tags, key, job.edge),
        ThumbnailKind::Model => model_picture(&tags, key, job.edge),
    }));
    let decoded = match made {
        Ok(Ok(image)) => color_image(&image).map_or(Decoded::Failed, Decoded::Picture),
        Ok(Err(TagLoadError::Changed { .. } | TagLoadError::Cancelled)) => Decoded::Overtaken,
        Ok(Err(
            TagLoadError::NoReference
            | TagLoadError::UnknownGroup(_)
            | TagLoadError::NotFound { .. }
            | TagLoadError::Unreadable { .. }
            | TagLoadError::NotUsable { .. }
            | TagLoadError::Cyclic { .. },
        )) => Decoded::Failed,
        Err(_) => {
            eprintln!("decoding the thumbnail of {} crashed", key.name);
            Decoded::Failed
        }
    };
    (decoded, tags.finish())
}

/// `kit` with tables of its own, for one model. Its render geometry is read
/// whole and is large; scrolling through a library in the shared tables would
/// push out every tag the open pages have use for.
fn passing(kit: &TagKit) -> TagKit {
    let instances = TagInstances::new(TagInstancesPolicy { kept_bytes: KEPT_BY_ONE_DECODE });
    TagKit::new(
        TagStore::new(Arc::clone(kit.store().backend()), instances, OpenTags::default()),
        Arc::from(kit.definitions_root()),
        RuntimeTags::new(KEPT_BY_ONE_DECODE),
    )
}

/// `image` for egui; `None` for one without pixels, or with fewer than its
/// size says.
fn color_image(image: &ThumbnailImage) -> Option<egui::ColorImage> {
    let ThumbnailImage { rgba, width, height } = image;
    (*width > 0 && *height > 0 && rgba.len() == width * height * 4)
        .then(|| egui::ColorImage::from_rgba_unmultiplied([*width, *height], rgba))
}

#[cfg(test)]
impl Thumbnails {
    /// Start no decode from here on: what is asked for stays asked for.
    pub(in crate::app) fn hold(&self) {
        self.0.state().held = true;
    }

    /// The tag of every thumbnail asked for so far, made or not, in order.
    pub(in crate::app) fn asked(&self) -> Vec<(TagKey, ThumbnailKind)> {
        let state = self.0.state();
        let mut asked: Vec<Id> =
            state.entries.keys().chain(state.waiting.keys()).chain(state.running.keys()).cloned().collect();
        asked.sort_by(|(a, a_kind), (b, b_kind)| {
            a.cmp(b).then_with(|| (*a_kind == ThumbnailKind::Model).cmp(&(*b_kind == ThumbnailKind::Model)))
        });
        asked.dedup();
        asked
    }

    /// As if a decode of `tag` for `edge` had just ended: in a picture of
    /// `size`, or without one.
    pub(in crate::app) fn land(&self, tag: &TagKey, kind: ThumbnailKind, edge: u32, size: Option<[usize; 2]>) {
        let id = (tag.clone(), kind);
        let number = {
            let mut state = self.0.state();
            let drawn = state.draw();
            let number = state.tick();
            state.waiting.remove(&id);
            state.running.insert(id.clone(), Running { number, drawn, changes: Vec::new() });
            number
        };
        let decoded =
            size.map_or(Decoded::Failed, |size| Decoded::Picture(egui::ColorImage::filled(size, egui::Color32::WHITE)));
        self.0.land(id, number, edge, decoded, TagReadList::default());
    }
}

/// Up to `count` tags of `group` out of the editing kit of `game`, with one
/// job's reader to decode them with. `None` without that kit.
#[cfg(test)]
pub(super) fn kit_tags(
    game: crate::core::game::GameId,
    group: [u8; 4],
    extension: &str,
    count: usize,
) -> Option<(blam_sim::tag_files::Tags, Vec<TagKey>)> {
    let root = crate::core::test_kits::kit_tags(game);
    if !root.is_dir() {
        eprintln!("skip {}: {} missing", game.as_str(), root.display());
        return None;
    }
    let definitions = crate::core::bundled::locate_definitions_root();
    let tags = crate::core::source::store::loose_tags(root.clone(), game, &definitions);
    let store = tags.kit().store().id();
    let keys: Vec<TagKey> = walkdir::WalkDir::new(&root)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
        .filter(|found| found.path().extension().is_some_and(|found| found.eq_ignore_ascii_case(extension)))
        .filter_map(|found| {
            let relative = found.path().strip_prefix(&root).ok()?.with_extension("");
            let name = blam_tags::TagName::new(&crate::core::tag_path::relative_tag_path(&relative));
            Some(TagKey { store, group: u32::from_be_bytes(group), name })
        })
        .take(count)
        .collect();
    assert!(!keys.is_empty(), "{}: no .{extension} tags under {}", game.as_str(), root.display());
    Some((tags, keys))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::kits::KitId;
    use blam_tags::tag_file_backends::TagSource;
    use blam_tags::{ChangeCause, ChangedParts, TagChange, TagName};
    use blam_tags::tag_files::tag_files_sync::TagFileStamp;
    use std::path::Path;

    const BITMAP: u32 = u32::from_be_bytes(*b"bitm");

    fn kit(root: &Path) -> TagKit {
        let source = TagSource::LooseFolder {
            root: root.to_path_buf(),
            game: Some(crate::core::game::GameId::Halo3),
            definitions_root: crate::core::bundled::locate_definitions_root(),
        };
        crate::core::source::store::tag_kit(&source, &crate::core::bundled::locate_definitions_root())
    }

    fn key(kit: &TagKit, name: &str) -> TagKey {
        TagKey { store: kit.store().id(), group: BITMAP, name: TagName::new(name) }
    }

    /// A store that decodes nothing by itself, and a kit to ask it for.
    fn held() -> (Thumbnails, TagKit) {
        let thumbnails = Thumbnails::new(&egui::Context::default());
        thumbnails.hold();
        (thumbnails, kit(Path::new("<no kit root>")))
    }

    fn names(thumbnails: &Thumbnails) -> Vec<String> {
        thumbnails.asked().iter().map(|(key, _)| key.name.to_string()).collect()
    }

    /// The budget is of bytes. What is on screen stays whatever it adds up
    /// to; past the budget, what was drawn longest ago goes first.
    #[test]
    fn pictures_on_screen_survive_the_budget_and_the_oldest_go_first() {
        const SIZE: [usize; 2] = [2048, 1024];
        const EACH: usize = SIZE[0] * SIZE[1] * 4;
        let (thumbnails, kit) = held();
        thumbnails.begin_pass(1);
        for index in 0..9 {
            thumbnails.land(&key(&kit, &format!("shown{index}")), ThumbnailKind::Bitmap, 2048, Some(SIZE));
        }
        assert_eq!(thumbnails.bytes(), 9 * EACH, "over the budget, and all on screen");

        thumbnails.begin_pass(2);
        assert!(thumbnails.get(&kit, &key(&kit, "shown0"), ThumbnailKind::Bitmap, 2048).texture().is_some());
        thumbnails.begin_pass(3);
        assert_eq!(thumbnails.bytes(), KEPT_AFTER_EVICTION);
        thumbnails.land(&key(&kit, "new"), ThumbnailKind::Bitmap, 2048, Some(SIZE));
        assert_eq!(thumbnails.bytes(), THUMBNAIL_BYTES);
        assert_eq!(names(&thumbnails), ["new", "shown0", "shown3", "shown4", "shown5", "shown6", "shown7", "shown8"]);
    }

    /// A picture smaller than asked is shown while the larger one is made; a
    /// tag that has no larger one is not asked again.
    #[test]
    fn a_small_picture_stands_in_for_a_larger_one() {
        let (thumbnails, kit) = held();
        let (large, small) = (key(&kit, "large"), key(&kit, "small"));
        thumbnails.land(&large, ThumbnailKind::Bitmap, 96, Some([96, 48]));
        thumbnails.land(&small, ThumbnailKind::Bitmap, 96, Some([32, 32]));
        let waiting = || thumbnails.0.state().waiting.len();
        for tag in [&large, &small] {
            assert!(thumbnails.get(&kit, tag, ThumbnailKind::Bitmap, 96).texture().is_some());
        }
        assert_eq!(waiting(), 0);
        assert!(thumbnails.get(&kit, &small, ThumbnailKind::Bitmap, 256).texture().is_some());
        assert_eq!(waiting(), 0, "32 pixels are all it has");
        assert!(thumbnails.get(&kit, &large, ThumbnailKind::Bitmap, 256).texture().is_some());
        assert_eq!(waiting(), 1);
        assert!(matches!(thumbnails.get(&kit, &large, ThumbnailKind::Model, 96), ThumbnailState::Loading));
    }

    /// Rows on screen are decoded first, in the order drawn; those scrolled
    /// past wait for a worker of their own.
    #[test]
    fn rows_on_screen_are_decoded_before_rows_scrolled_past() {
        let (thumbnails, kit) = held();
        for (pass, tags) in [(1, ["a", "b"]), (3, ["d", "c"])] {
            thumbnails.begin_pass(pass);
            for tag in tags {
                assert!(matches!(
                    thumbnails.get(&kit, &key(&kit, tag), ThumbnailKind::Bitmap, 96),
                    ThumbnailState::Loading
                ));
            }
        }
        let mut state = thumbnails.0.state();
        let mut take = |rows| state.take(rows).map(|job| job.id.0.name.to_string());
        assert_eq!(take(Rows::ScrolledPast), None, "gives way");
        assert_eq!(take(Rows::OnScreen).as_deref(), Some("d"));
        assert_eq!(take(Rows::OnScreen).as_deref(), Some("c"));
        assert_eq!(take(Rows::OnScreen), None);
        assert_eq!(take(Rows::ScrolledPast).as_deref(), Some("a"));
        assert_eq!(take(Rows::ScrolledPast).as_deref(), Some("b"));
    }

    /// What nothing drew for a minute is given back, and what is on screen in
    /// a window that stands still is not.
    #[test]
    fn a_minute_out_of_sight_gives_the_pictures_back() {
        let (thumbnails, kit) = held();
        let shown = key(&kit, "shown");
        thumbnails.begin_pass(1);
        thumbnails.land(&shown, ThumbnailKind::Bitmap, 8, Some([8, 8]));
        let mut state = thumbnails.0.state();
        state.now += HIDDEN_FOR;
        state.pass = 2;
        assert!(state.sweep().is_empty(), "on screen until the pass after says otherwise");
        state.now += SWEEP_EVERY;
        state.pass = 3;
        assert_eq!(state.sweep().len(), 1);
        assert_eq!(state.bytes, 0);
    }

    #[test]
    fn device_replacement_recreates_pictures_without_retrying_failures() {
        let (thumbnails, kit) = held();
        let ctx = &thumbnails.0.ctx;
        let manager = ctx.tex_manager();
        manager.write().set_retain_images(true);
        let icon = ctx.load_texture(
            "icon",
            egui::ColorImage::filled([1, 1], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let (shown, failed, running) = (key(&kit, "shown"), key(&kit, "failed"), key(&kit, "running"));
        thumbnails.land(&shown, ThumbnailKind::Bitmap, 8, Some([8, 8]));
        thumbnails.land(&failed, ThumbnailKind::Bitmap, 8, None);
        let previous = thumbnails.get(&kit, &shown, ThumbnailKind::Bitmap, 8).texture().unwrap().id();
        thumbnails.get(&kit, &running, ThumbnailKind::Model, 8);
        let job = thumbnails.0.state().take(Rows::OnScreen).expect("the model decode started");

        assert!(manager.read().retained_image(previous).is_none());
        ctx.reupload_all_textures();
        thumbnails.forget_gpu_textures();
        assert_eq!(thumbnails.bytes(), 0);
        assert!(matches!(thumbnails.get(&kit, &failed, ThumbnailKind::Bitmap, 8), ThumbnailState::Failed));
        assert!(matches!(thumbnails.get(&kit, &shown, ThumbnailKind::Bitmap, 8), ThumbnailState::Loading));
        assert!(matches!(thumbnails.get(&kit, &running, ThumbnailKind::Model, 8), ThumbnailState::Loading));
        assert_eq!(thumbnails.0.state().waiting.len(), 1, "only the old picture gets requested again");
        let picture = || Decoded::Picture(egui::ColorImage::filled([8, 8], egui::Color32::WHITE));
        thumbnails.0.land(job.id, job.number, job.edge, picture(), TagReadList::default());
        let job = thumbnails.0.state().take(Rows::OnScreen).expect("the picture is requested again");
        thumbnails.0.land(job.id, job.number, job.edge, picture(), TagReadList::default());
        let rebuilt = thumbnails.get(&kit, &shown, ThumbnailKind::Bitmap, 8).texture().unwrap().id();
        let model = thumbnails.get(&kit, &running, ThumbnailKind::Model, 8).texture().unwrap().id();

        let mut delta = manager.write().take_delta();
        assert_ne!(rebuilt, previous);
        assert!(delta.free.contains(&previous));
        assert!(!delta.set.contains_key(&previous));
        assert!([icon.id(), rebuilt, model].into_iter().all(|id| delta.set[&id][0].is_whole()));
        delta.clear();
    }

    /// A tag that cannot be decoded is tried once, and again when its file
    /// changes. An unsaved edit is no change: thumbnails show saved tags.
    #[test]
    fn a_failure_is_remembered_until_the_tag_is_written() {
        let folder = crate::core::test_kits::guarded_temp_dir("thumbnail-failure");
        let kit = kit(folder.path());
        let tag = key(&kit, r"ui\missing");
        let (thumbnails, _) = held();
        assert!(matches!(thumbnails.get(&kit, &tag, ThumbnailKind::Bitmap, 96), ThumbnailState::Loading));
        let job = thumbnails.0.state().take(Rows::OnScreen).expect("it was asked for");
        let (decoded, reads) = decode(&job);
        thumbnails.0.land(job.id, job.number, job.edge, decoded, reads);
        let failed = || matches!(thumbnails.get(&kit, &tag, ThumbnailKind::Bitmap, 256), ThumbnailState::Failed);
        assert!(failed());

        let change = |to| ChangeBatch {
            kit: KitId(0),
            changes: vec![TagChange {
                tag: tag.clone(),
                from: TagVersion::Missing,
                to,
                parts: ChangedParts::Whole,
                cause: ChangeCause::Disk,
                settled: true,
            }],
            entries: vec![None],
        };
        thumbnails.changed(&change(TagVersion::Document { id: 1, revision: 1 }));
        assert!(failed(), "not saved");
        let file = folder.path().join("written.bitmap");
        std::fs::write(&file, b"bitmap").unwrap();
        thumbnails.changed(&change(TagVersion::File(TagFileStamp::of_file(&file).unwrap())));
        assert!(!failed(), "asked for again");
    }

    #[test]
    fn a_replaced_file_cannot_be_overwritten_by_a_stale_decode() {
        let folder = crate::core::test_kits::guarded_temp_dir("thumbnail-replaced");
        let (thumbnails, kit) = held();
        let tag = key(&kit, "replacement");
        thumbnails.land(&tag, ThumbnailKind::Bitmap, 8, Some([8, 8]));
        let previous = thumbnails.get(&kit, &tag, ThumbnailKind::Bitmap, 8).texture().unwrap().id();
        thumbnails.get(&kit, &tag, ThumbnailKind::Bitmap, 16);
        let job = thumbnails.0.state().take(Rows::OnScreen).expect("larger thumbnail");
        let file = folder.path().join("replacement.bitmap");
        std::fs::write(&file, b"replacement").unwrap();
        let new = TagVersion::File(TagFileStamp::of_file(&file).unwrap());
        thumbnails.changed(&ChangeBatch {
            kit: KitId(0),
            changes: vec![TagChange {
                tag: tag.clone(),
                from: TagVersion::Missing,
                to: new.clone(),
                parts: ChangedParts::Whole,
                cause: ChangeCause::Disk,
                settled: true,
            }],
            entries: vec![None],
        });
        let mut reads = TagReadList::default();
        reads.set(&tag, TagVersion::Missing);
        let manager = thumbnails.0.ctx.tex_manager();
        manager.write().take_delta().clear();
        let picture = || Decoded::Picture(egui::ColorImage::filled([16, 16], egui::Color32::WHITE));
        thumbnails.0.land(job.id, job.number, job.edge, picture(), reads);
        assert!(manager.write().take_delta().is_empty(), "stale pixels never enter the texture manager");
        assert_eq!(thumbnails.get(&kit, &tag, ThumbnailKind::Bitmap, 16).texture().unwrap().id(), previous);
        let job = thumbnails.0.state().take(Rows::OnScreen).expect("retried thumbnail");
        let mut reads = TagReadList::default();
        reads.set(&tag, new);
        thumbnails.0.land(job.id, job.number, job.edge, picture(), reads);
        assert_ne!(thumbnails.get(&kit, &tag, ThumbnailKind::Bitmap, 16).texture().unwrap().id(), previous);
    }

    #[test]
    fn a_running_decode_compares_each_dependency_to_its_latest_saved_version() {
        let folder = crate::core::test_kits::guarded_temp_dir("thumbnail-change-order");
        let (thumbnails, kit) = held();
        let tag = key(&kit, "picture");
        let dependency = key(&kit, "dependency");
        let other = key(&kit, "other");
        thumbnails.get(&kit, &tag, ThumbnailKind::Model, 16);
        let job = thumbnails.0.state().take(Rows::OnScreen).expect("the decode started");

        let file = folder.path().join("dependency.bitmap");
        std::fs::write(&file, b"dependency").unwrap();
        let saved = TagVersion::File(TagFileStamp::of_file(&file).unwrap());
        let change = |tag: &TagKey, from, to| TagChange {
            tag: tag.clone(),
            from,
            to,
            parts: ChangedParts::Whole,
            cause: ChangeCause::Disk,
            settled: true,
        };
        let notify = |changes: Vec<TagChange>| {
            thumbnails.changed(&ChangeBatch { kit: KitId(0), entries: vec![None; changes.len()], changes });
        };
        notify(vec![change(&dependency, TagVersion::Missing, saved.clone())]);
        notify(vec![change(&dependency, saved.clone(), TagVersion::Missing)]);
        notify(vec![
            change(&dependency, TagVersion::Missing, TagVersion::Document { id: 1, revision: 1 }),
            change(&other, TagVersion::Missing, saved),
        ]);

        let mut reads = TagReadList::default();
        reads.set(&dependency, TagVersion::Missing);
        let picture = Decoded::Picture(egui::ColorImage::filled([16, 16], egui::Color32::WHITE));
        thumbnails.0.land(job.id, job.number, job.edge, picture, reads);
        assert!(thumbnails.get(&kit, &tag, ThumbnailKind::Model, 16).texture().is_some());
    }

    /// A closed kit's pictures go, and a decode that was running for it lands
    /// nowhere.
    #[test]
    fn a_closed_kit_leaves_nothing_behind() {
        let (thumbnails, kit) = held();
        let (made, running) = (key(&kit, "made"), key(&kit, "running"));
        thumbnails.land(&made, ThumbnailKind::Bitmap, 8, Some([8, 8]));
        thumbnails.get(&kit, &running, ThumbnailKind::Bitmap, 8);
        let job = thumbnails.0.state().take(Rows::OnScreen).expect("it was asked for");
        thumbnails.get(&kit, &key(&kit, "waiting"), ThumbnailKind::Bitmap, 8);

        thumbnails.forget_kit(kit.store().id());
        let manager = thumbnails.0.ctx.tex_manager();
        manager.write().take_delta().clear();
        let picture = Decoded::Picture(egui::ColorImage::filled([8, 8], egui::Color32::WHITE));
        thumbnails.0.land(job.id, job.number, job.edge, picture, TagReadList::default());
        assert!(manager.write().take_delta().is_empty(), "closed-kit pixels never enter the texture manager");
        assert!(thumbnails.asked().is_empty());
        assert_eq!(thumbnails.bytes(), 0);
    }
}
