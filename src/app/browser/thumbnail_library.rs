//! The thumbnail libraries: a kit's tags of one kind as a searchable grid.
//! It owns what the Bitmap Library and the Model Library share: their state,
//! the bounded thumbnail cache, the cell metrics and grid arithmetic, the
//! toolbar, the cells, and the worker queue. What differs between them — which
//! tags are listed, how a thumbnail is made, and what a cell's menu offers — is
//! a [`ThumbnailSource`], implemented in `bitmap_browser` and `model_browser`.

use super::*;
use std::marker::PhantomData;
use crate::app::shell::spawn_background;

/// How many decoded thumbnails are held at once.
///
/// Each is a GPU texture, so this cannot be the unbounded map the tag editor's
/// `bitmap_previews` is: that one holds a full-resolution RGBA buffer plus a
/// texture per bitmap the user opened, which is fine for a handful of tabs and
/// ruinous across a kit with thousands of bitmaps. Dropping the handle frees
/// the texture.
pub(in crate::app) const THUMBNAIL_CACHE_CAP: usize = 512;

/// How many are dropped once the cap is passed.
///
/// A batch, rather than one per insert: eviction scans the cache for the least
/// recently drawn entries, and doing that on every new thumbnail while the user
/// scrolls would be the most expensive thing in the frame.
pub(in crate::app) const THUMBNAIL_EVICT_BATCH: usize = 128;

/// Decode jobs allowed to run at once.
///
/// A fast scroll can want a hundred new thumbnails in a frame; without a bound
/// that is a hundred threads, all reading tags off the same disk. Four keeps
/// the queue moving without the frame ever waiting on it.
pub(in crate::app) const MAX_DECODES_IN_FLIGHT: usize = 4;

pub(in crate::app) const MIN_CELL: f32 = 48.0;
pub(in crate::app) const MAX_CELL: f32 = 224.0;
pub(in crate::app) const DEFAULT_CELL: f32 = 96.0;

/// Room under the image for the name and the group.
pub(in crate::app) const CELL_CAPTION: f32 = 30.0;
pub(in crate::app) const CELL_GAP: f32 = 8.0;

/// The edge a hover preview asks its thumbnail to be decoded at.
pub(in crate::app) const HOVER_THUMBNAIL_EDGE: u32 = 256;

/// The edge a grid cell `cell` points wide asks its thumbnail to be decoded
/// at: twice the cell, so it stays sharp on a high-DPI display.
pub(in crate::app) fn cell_thumbnail_edge(cell: f32) -> u32 {
    ((cell * 2.0).round() as u32).max(MIN_CELL as u32)
}

/// A bounded, least-recently-drawn thumbnail cache.
///
/// `None` is cached as well as `Some`: a bitmap that fails to decode — an empty
/// tag, an unsupported format — must not be retried on every frame it is
/// visible, which is what made the shader editor's inline thumbnails cache
/// their failures too.
#[derive(Default)]
pub(in crate::app) struct ThumbnailCache {
    pub(in crate::app) entries: HashMap<String, Thumbnail>,
    /// Monotonic draw counter; `Thumbnail::used` is a stamp from it.
    clock: u64,
    /// The egui pass a grid last drew in, and the clock when that pass began.
    /// Thumbnails used since then are on screen and never evicted: with more
    /// visible cells than the cap, evicting them made the grid re-decode
    /// forever and never settle. `None` until a grid draws: a cache filled
    /// outside any pass (a worker's batch, a test) protects nothing.
    frame: u64,
    frame_start: Option<u64>,
}

pub(in crate::app) struct Thumbnail {
    texture: Option<egui::TextureHandle>,
    used: u64,
    /// The edge it was asked to be decoded at (`u32::MAX` for one that could
    /// not be made, which no size will fix). Cached by key alone, a
    /// thumbnail decoded for a small cell was drawn soft in a large one, or
    /// in a hover preview, until it happened to be evicted.
    edge: u32,
    /// The loose file's modified time when this was decoded; `None` for tags
    /// that live in a pak or cache, which do not change underneath.
    modified: Option<std::time::SystemTime>,
}

/// A loose tag's modified time, from its `file:` key.
fn loose_tag_modified(key: &str) -> Option<std::time::SystemTime> {
    let path = file_key_path(key)?;
    std::fs::metadata(path).ok()?.modified().ok()
}

/// A cached thumbnail: made, or tried and failed (done, so not loading).
#[derive(Clone)]
pub(in crate::app) enum CachedThumbnail {
    Ready(egui::TextureHandle),
    Failed,
}

impl CachedThumbnail {
    pub(in crate::app) fn texture(self) -> Option<egui::TextureHandle> {
        match self {
            Self::Ready(texture) => Some(texture),
            Self::Failed => None,
        }
    }
}

impl ThumbnailCache {
    /// The thumbnail cached for `key`; `None` when nothing is cached yet.
    pub(in crate::app) fn get(&mut self, key: &str) -> Option<CachedThumbnail> {
        self.clock += 1;
        let clock = self.clock;
        let thumbnail = self.entries.get_mut(key)?;
        thumbnail.used = clock;
        Some(thumbnail.texture.clone().map_or(CachedThumbnail::Failed, CachedThumbnail::Ready))
    }

    #[cfg(test)]
    pub(in crate::app) fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    /// Whether the cached thumbnail for `key` will do at `edge`: there is one,
    /// and it was decoded at least that large (or cannot be made at all).
    pub(in crate::app) fn covers(&self, key: &str, edge: u32) -> bool {
        self.entries.get(key).is_some_and(|thumbnail| thumbnail.texture.is_none() || thumbnail.edge >= edge)
    }

    /// Cache `texture` for `key` as if it were decoded just now, from the
    /// file as it is.
    #[cfg(test)]
    pub(in crate::app) fn insert(&mut self, key: String, texture: Option<egui::TextureHandle>) {
        let modified = loose_tag_modified(&key);
        self.insert_at(key, texture, u32::MAX, modified);
    }

    /// Note that drawing is in egui pass `frame`, so what it uses from here
    /// on counts as on screen.
    pub(in crate::app) fn mark_frame(&mut self, frame: u64) {
        if frame != self.frame || self.frame_start.is_none() {
            self.frame = frame;
            self.frame_start = Some(self.clock);
        }
    }


    /// Cache `texture` for `key`, decoded for `edge` from the file as it was
    /// at `modified`. That time is read before the decode, not here: a save
    /// landing while the worker decoded would otherwise store the stale
    /// thumbnail under the new time, and `revalidate` would never drop it.
    pub(in crate::app) fn insert_at(
        &mut self,
        key: String,
        texture: Option<egui::TextureHandle>,
        edge: u32,
        modified: Option<std::time::SystemTime>,
    ) {
        self.clock += 1;
        let used = self.clock;
        self.entries.insert(
            key,
            Thumbnail {
                texture,
                used,
                edge,
                modified,
            },
        );
        if self.entries.len() > THUMBNAIL_CACHE_CAP {
            self.evict_oldest();
        }
    }

    fn evict_oldest(&mut self) {
        // Only what was not drawn in the latest pass. When everything was,
        // the cache stays over the cap for as long as that many are shown.
        let frame_start = self.frame_start.unwrap_or(u64::MAX);
        let mut by_age: Vec<(u64, String)> = self
            .entries
            .iter()
            .filter(|(_, thumbnail)| thumbnail.used <= frame_start)
            .map(|(key, thumbnail)| (thumbnail.used, key.clone()))
            .collect();
        by_age.sort_unstable_by_key(|(used, _)| *used);
        for (_, key) in by_age.into_iter().take(THUMBNAIL_EVICT_BATCH) {
            self.entries.remove(&key);
        }
    }

    /// Keep what is still right after the kit's entries changed: a thumbnail
    /// whose tag is still listed and whose file has not been modified since it
    /// was decoded. The libraries used to clear everything on any generation
    /// bump (a save elsewhere, a rename, the periodic refresh noticing one
    /// file) and re-read and re-decode every visible thumbnail.
    ///
    /// Only the listing half runs here; the file times are read by
    /// [`drop_modified_thumbnails`] off the UI thread in the app, since a cache
    /// holds up to 512 entries and each would be a stat.
    #[cfg(test)]
    pub(in crate::app) fn revalidate(&mut self, still_listed: impl Fn(&str) -> bool) {
        self.forget_unlisted(still_listed);
        self.entries.retain(|key, thumbnail| loose_tag_modified(key) == thumbnail.modified);
    }

    /// Drop the thumbnails whose tag is no longer listed. Touches no file.
    pub(in crate::app) fn forget_unlisted(&mut self, still_listed: impl Fn(&str) -> bool) {
        self.entries.retain(|key, _| still_listed(key));
    }
}

/// Drop the cached thumbnails of loose files modified since they were
/// decoded. Meant for a worker: the file times are read with the lock
/// released, and an entry is removed only if it still holds the time that
/// was checked, so a fresh decode stored meanwhile is kept. Returns whether
/// anything was dropped.
pub(in crate::app) fn drop_modified_thumbnails(thumbnails: &Mutex<ThumbnailCache>) -> bool {
    let decoded: Vec<(String, Option<std::time::SystemTime>)> = match thumbnails.lock() {
        Ok(cache) => cache
            .entries
            .iter()
            .filter(|(key, _)| file_key_path(key).is_some())
            .map(|(key, thumbnail)| (key.clone(), thumbnail.modified))
            .collect(),
        Err(_) => return false,
    };
    let stale: Vec<(String, Option<std::time::SystemTime>)> = decoded
        .into_iter()
        .filter(|(key, modified)| loose_tag_modified(key) != *modified)
        .collect();
    if stale.is_empty() {
        return false;
    }
    let Ok(mut cache) = thumbnails.lock() else {
        return false;
    };
    let mut dropped = false;
    for (key, modified) in stale {
        if cache.entries.get(&key).is_some_and(|thumbnail| thumbnail.modified == modified) {
            cache.entries.remove(&key);
            dropped = true;
        }
    }
    dropped
}

/// A bitmap decoded small enough to draw in a grid cell.
pub(in crate::app) struct ThumbnailImage {
    pub(in crate::app) rgba: Vec<u8>,
    pub(in crate::app) width: usize,
    pub(in crate::app) height: usize,
}

/// How many `cell`-wide thumbnails fit across `usable` points.
///
/// `n` cells occupy `n` widths and the `n - 1` gaps between them — there is no
/// gap after the last one — so the largest `n` that fits is
/// `(usable + gap) / (cell + gap)`, floored.
///
/// Counting a trailing gap that is never drawn, or leaving out the scrollbar the
/// caller subtracts before calling, both round this up by one and draw the
/// rightmost thumbnail half off the edge of the pane.
pub(in crate::app) fn grid_columns(usable: f32, cell: f32) -> usize {
    (((usable + CELL_GAP) / (cell + CELL_GAP)).floor() as usize).max(1)
}

/// One kind of tag a thumbnail library lists, and how it draws them.
pub(in crate::app) trait ThumbnailSource: Sized + 'static {
    /// Salts the grid's scroll area, one per library.
    const ID_SALT: &'static str;
    /// The toolbar's count: "12 of 40 {PLURAL}".
    const PLURAL: &'static str;
    const SEARCH_HINT: &'static str;
    /// Shown while the kit is indexed and nothing is listed yet.
    const INDEXING: &'static str;
    /// Shown when the kit has none at all.
    const NONE_IN_KIT: &'static str;
    /// Shown when the search matches none: "No {SINGULAR} matches that search."
    const SINGULAR: &'static str;
    /// Prefix of the thumbnail textures' debug names.
    const TEXTURE_PREFIX: &'static str;
    /// The one item a cell's right-click menu offers. Choosing it sends
    /// [`CellAction::MenuAction`].
    const MENU_ITEM: &'static str;
    /// The icon leading [`Self::MENU_ITEM`], if it has one.
    const MENU_ICON: Option<ButtonIcon>;
    /// Which library this is, for the commands its cells send.
    const LIBRARY: Library;
    /// Why a worker sent no thumbnail, when it panicked.
    const CRASHED: &'static str;

    fn library(view: &KitView) -> &ThumbnailLibrary<Self>;
    fn library_mut(view: &mut KitView) -> &mut ThumbnailLibrary<Self>;
    /// Whether the library lists this tag.
    fn lists(entry: &TagEntry) -> bool;
    /// The group line under a cell's name.
    fn caption(entry: &TagEntry) -> &'static str;
    /// A cell's hover text, after its path.
    fn hover_hint(entry: &TagEntry) -> &'static str;
    /// Make the thumbnail, on a worker thread. The caller catches a panic.
    fn render(
        source: &TagSource,
        entry: &TagEntry,
        max_edge: u32,
    ) -> Result<ThumbnailImage, String>;
    fn message(
        stamp: KitStamp,
        key: String,
        result: Result<ThumbnailImage, String>,
        modified: Option<std::time::SystemTime>,
    ) -> WorkerMessage;
}

/// One kit's thumbnail library of one kind.
pub(in crate::app) struct ThumbnailLibrary<S> {
    pub(in crate::app) filter: String,
    pub(in crate::app) cell_size: f32,
    /// Every listed tag in the kit, snapshotted rather than re-scanned per
    /// frame.
    entries: Vec<TagEntry>,
    /// The kit generation `entries` was taken at, so a reload refreshes it.
    entries_for: Option<u64>,
    /// Indices into `entries` matching `filter`.
    matches: Vec<usize>,
    /// The query `matches` was computed for. Filtering tens of thousands of
    /// entries is cheap once and wasteful sixty times a second.
    matched_for: Option<String>,
    /// Shared with hover previews, which read it from inside draw code.
    pub(in crate::app) thumbnails: Arc<Mutex<ThumbnailCache>>,
    /// Keys with a job running, so a cell is not queued twice while its
    /// thread works.
    pub(in crate::app) pending: HashSet<String>,
    /// The edge each pending job was asked for, recorded with its result.
    pending_edges: HashMap<String, u32>,
    /// Set once the "scan the whole kit" request has gone out, so the library
    /// does not ask again every frame it is drawn.
    requested_scan: bool,
    source: PhantomData<S>,
}

impl<S> Default for ThumbnailLibrary<S> {
    fn default() -> Self {
        Self {
            filter: String::new(),
            cell_size: 0.0,
            entries: Vec::new(),
            entries_for: None,
            matches: Vec::new(),
            matched_for: None,
            thumbnails: Arc::default(),
            pending: HashSet::new(),
            pending_edges: HashMap::new(),
            requested_scan: false,
            source: PhantomData,
        }
    }
}

impl<S> ThumbnailLibrary<S> {
    fn cell_size(&self) -> f32 {
        if self.cell_size <= 0.0 {
            DEFAULT_CELL
        } else {
            self.cell_size.clamp(MIN_CELL, MAX_CELL)
        }
    }
}

/// What a library cell asked for this frame, returned to the grid's caller
/// to run once the draw is done.
pub(in crate::app) enum CellAction {
    /// Open the cell's tag (double-click).
    Open(String),
    /// The cell's right-click menu item.
    MenuAction(String),
    BrowserAction(BrowserAction),
}

/// The two thumbnail libraries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Library {
    Bitmaps,
    Models,
}

/// Draw one kit's library pane.
/// Its contents are refreshed beforehand, by
/// [`Baboon::refresh_thumbnail_library`]: that snapshots the kit's tags
/// and may start a scan.
pub(in crate::app) fn draw_thumbnail_library<S: ThumbnailSource>(
    cx: &Ctx,
    ui: &mut Ui,
    kit_index: usize,
    library: &mut ThumbnailLibrary<S>,
) {
    let cell = library.cell_size();
    let total = library.matches.len();
    let all = library.entries.len();
    let scanning = cx.model.kits[kit_index].scanning_entries;
    // Its cells' drags carry this kit, not the last browser drawn.
    super::selection::set_drag_kit(ui, cx.model.kits[kit_index].id);

    draw_thumbnail_library_toolbar::<S>(ui, library, total, all, scanning);
    ui.separator();

    if all == 0 {
        ui.add_space(12.0);
        ui.label(
            RichText::new(if scanning {
                S::INDEXING
            } else {
                S::NONE_IN_KIT
            })
            .color(subtle_dark()),
        );
        return;
    }
    if total == 0 {
        ui.add_space(12.0);
        ui.label(
            RichText::new(format!(
                "No {} matches that search. {all} in this workspace.",
                S::SINGULAR
            ))
            .color(subtle_dark()),
        );
        return;
    }

    draw_thumbnail_grid::<S>(cx, ui, kit_index, library, cell, total);
}

fn draw_thumbnail_library_toolbar<S: ThumbnailSource>(
    ui: &mut Ui,
    library: &mut ThumbnailLibrary<S>,
    shown: usize,
    total: usize,
    scanning: bool,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Search").color(subtle_dark()));
        ui.add(
            crate::app::ui_kit::singleline_text_edit(&mut library.filter)
                .hint_text(placeholder_text(S::SEARCH_HINT))
                .desired_width(240.0),
        )
        .on_hover_text(
            "Space is AND, | is OR, ^foo and foo$ anchor to the start and end of the name — \
             the same search the tag browser uses.",
        );
        if ui.button("Clear").clicked() {
            library.filter.clear();
        }

        ui.separator();
        ui.label(RichText::new("Size").color(subtle_dark()));
        let mut cell = library.cell_size();
        if plain_railed_slider(
            ui,
            egui::Slider::new(&mut cell, MIN_CELL..=MAX_CELL)
                .show_value(false)
                .clamping(egui::SliderClamping::Always),
            true,
            editor_bg(),
        )
        .changed()
        {
            library.cell_size = cell;
        }
        if ui.button("Reset").clicked() {
            library.cell_size = DEFAULT_CELL;
        }

        ui.separator();
        let count = if shown == total {
            format!("{total} {}", S::PLURAL)
        } else {
            format!("{shown} of {total} {}", S::PLURAL)
        };
        ui.label(RichText::new(count).color(subtle_dark()));
        if scanning {
            ui.spinner();
            ui.label(RichText::new("indexing…").color(subtle_dark()));
        }
    });
}

fn draw_thumbnail_grid<S: ThumbnailSource>(
    cx: &Ctx,
    ui: &mut Ui,
    kit_index: usize,
    library: &mut ThumbnailLibrary<S>,
    cell: f32,
    total: usize,
) {
    let row_height = cell + CELL_CAPTION + CELL_GAP;
    // Reserve the scrollbar before dividing. `available_width` here is the
    // width *outside* the scroll area, and the bar is taken from the inside
    // — count the full width and the rightmost column is drawn half off the
    // edge, which is what a wide window made obvious.
    let usable = (ui.available_width() - ui.spacing().scroll.allocated_width()).max(cell);
    let columns = grid_columns(usable, cell);
    let rows = total.div_ceil(columns);

    // Row virtualisation is what makes this affordable: `show_rows` hands
    // back only the visible band, so a kit with twenty thousand bitmaps
    // lays out the thirty on screen and queues jobs for those alone.
    let mut action: Option<CellAction> = None;
    // Indices into `library.entries` of the cells that asked for a thumbnail.
    let mut wanted: Vec<usize> = Vec::new();
    crate::app::ScrollArea::vertical()
        .id_salt((S::ID_SALT, kit_index))
        .auto_shrink([false, false])
        .show_rows(ui, row_stride_sans_spacing(ui, row_height), rows, |ui, row_range| {
            // The gap becomes the only spacing in play, horizontally and
            // vertically. egui's default `item_spacing` would otherwise be
            // added between every cell on top of it, and the column
            // arithmetic above would be short by one gap per cell. Each row
            // is then exactly `row_height` tall, the stride `show_rows` was
            // given once the outer spacing it adds is taken off.
            ui.spacing_mut().item_spacing = Vec2::new(CELL_GAP, 0.0);
            for row in row_range {
                ui.horizontal(|ui| {
                    for column in 0..columns {
                        let Some(index) = row
                            .checked_mul(columns)
                            .and_then(|start| start.checked_add(column))
                            .filter(|index| *index < total)
                        else {
                            break;
                        };
                        if let Some(requested) = draw_thumbnail_cell::<S>(
                            ui,
                            library,
                            index,
                            cell,
                            &mut wanted,
                        ) {
                            action = Some(requested);
                        }
                    }
                });
                ui.add_space(CELL_GAP);
            }
        });

    // Requested at twice the cell's point size, so the thumbnail still looks
    // right after the slider grows a little and on a high-DPI display.
    let max_edge = cell_thumbnail_edge(cell);
    let entries = wanted
        .into_iter()
        .filter_map(|index| library.entries.get(index).cloned())
        .collect();
    queue_thumbnails::<S>(cx, kit_index, library, entries, max_edge);
    // Sent rather than opened here. This runs inside `tree.ui`, and
    // `draw_tag_tiles` has moved the kit's `tag_tree` out for the duration —
    // so opening a tab here would insert it into the placeholder that is
    // thrown away when the real tree is put back. A command runs once the
    // frame's drawing is over, with the tree back in place.
    if let Some(action) = action {
        cx.send(BrowserCommand::LibraryCell {
            kit: cx.model.kits[kit_index].id,
            library: S::LIBRARY,
            action,
        });
    }
}

/// Which of `entries` a folder pane's Asset Browser shows, in order, as
/// indices. Worked out again only when the entries, the folder, the sort or
/// the asset kinds change: done every frame, it re-split the folder path for
/// every entry and lowercased each name to sort them, about 19 ms a frame at
/// the root of the Halo 3 kit. `entries_signature` names the entries; without
/// one nothing is kept.
pub(super) fn asset_grid_order(
    ui: &Ui,
    kit: KitId,
    pane_key: &str,
    pane: &FolderBrowserState,
    entries: &[TagEntry],
    entries_signature: Option<u64>,
) -> std::sync::Arc<[usize]> {
    use std::hash::{Hash, Hasher};
    let key = entries_signature.map(|signature| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (
            signature,
            entries.len(),
            &pane.rel_path,
            pane.sort,
            pane.asset_bitmaps,
            pane.asset_models,
        )
            .hash(&mut hasher);
        hasher.finish()
    });
    // Salted with the kit: a pane key is only its folder's path, so two kits
    // split side by side with a grid on the same folder shared one slot and
    // re-sorted each other's grid every frame.
    let id = egui::Id::unique(("asset_grid_order", kit, pane_key));
    if let Some(key) = key
        && let Some((cached, order)) = ui.data(|data| data.get_temp::<(u64, std::sync::Arc<[usize]>)>(id))
        && cached == key
    {
        return order;
    }
    let mut order: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            crate::core::source::entry_is_beneath_folder(entry, &pane.rel_path)
                && ((pane.asset_bitmaps && Bitmaps::lists(entry))
                    || (pane.asset_models && Models::lists(entry)))
        })
        .map(|(index, _)| index)
        .collect();
    match pane.sort {
        BrowserSort::Natural => {}
        BrowserSort::Name => order.sort_by_cached_key(|&index| {
            tag_leaf_name(&entries[index].display_path).to_ascii_lowercase()
        }),
        BrowserSort::Type => order.sort_by_cached_key(|&index| type_sort_key(&entries[index])),
    }
    let order: std::sync::Arc<[usize]> = std::sync::Arc::from(order);
    if let Some(key) = key {
        ui.data_mut(|data| data.insert_temp(id, (key, order.clone())));
    }
    order
}

/// A mixed folder grid using the same cells, caches, workers and commands as
/// the standalone bitmap and model libraries: a folder pane's Asset Browser.
/// The entries a folder's Asset Browser lays out, and the signature of the
/// result set they are (see [`FilterCache::signature`]), which keys the
/// grid's cached order; `None` while a search is still answering.
#[derive(Clone, Copy)]
pub(in crate::app) struct AssetGridRows<'a> {
    pub(in crate::app) entries: &'a [TagEntry],
    pub(in crate::app) signature: Option<u64>,
}

/// The kit's two thumbnail libraries, whose caches and workers a folder's
/// Asset Browser shares.
pub(in crate::app) struct AssetLibraries<'a> {
    pub(in crate::app) bitmaps: &'a mut ThumbnailLibrary<Bitmaps>,
    pub(in crate::app) models: &'a mut ThumbnailLibrary<Models>,
}

pub(in crate::app) fn draw_folder_asset_grid(
    cx: &Ctx,
    ui: &mut Ui,
    kit_index: usize,
    pane_key: &str,
    pane: &FolderBrowserState,
    rows: AssetGridRows<'_>,
    libraries: AssetLibraries<'_>,
) {
    let AssetGridRows { entries, signature: entries_signature } = rows;
    let AssetLibraries { bitmaps, models } = libraries;
    let order = asset_grid_order(ui, cx.model.kits[kit_index].id, pane_key, pane, entries, entries_signature);
    let visible: Vec<&TagEntry> = order.iter().map(|&index| &entries[index]).collect();
    // In place, and pruned only when the rows are a new list: cloning the
    // selection out and publishing it again cost a copy of every selected
    // key, and the prune a set of every row, each frame.
    let rows = asset_grid_rows(ui, pane_key, &order, &visible);
    update_multi(ui, |state| {
        state.assets = true;
        if !Arc::ptr_eq(&state.selection.rows, &rows) {
            state.selection.rows = rows;
            state.selection.retain_rows();
        }
    });

    let game = cx.model.kits[kit_index]
        .source
        .as_ref()
        .and_then(|source| source.game);
    if visible.is_empty() {
        ui.label(RichText::new("No matching assets in this folder").color(subtle_dark()));
        return;
    }
    let mut wanted_bitmaps = Vec::new();
    let mut wanted_models = Vec::new();
    let mut action = None;
    let cell = pane.asset_cell_size.clamp(MIN_CELL, MAX_CELL);
    let columns = grid_columns(
        (ui.available_width() - ui.spacing().scroll.allocated_width()).max(cell),
        cell,
    );
    // A row's full stride: the blank strip after the cells is this tall, so
    // each row is exactly this high with no space added between rows.
    let height = cell + CELL_CAPTION + CELL_GAP;
    if browser_navigation_building(ui) {
        browser_navigation_columns(ui, columns, height);
        for entry in &visible {
            register_browser_navigation(ui, &entry.key, browser_asset_navigation_id(ui, &entry.key));
            register_browser_name(ui,&entry.key,tag_path::name(&entry.display_path));
        }
    }
    let mut scroll = ScrollArea::vertical().id_salt(("folder_assets", pane_key)).auto_shrink([false, false]);
    if let Some((key, _)) = browser_navigation_target(ui)
        && let Some(index) = visible.iter().position(|entry| entry.key == key)
    {
        scroll = scroll.vertical_scroll_offset(asset_grid_scroll_offset(index, columns, height));
    }
    scroll
        .show_rows(ui, row_stride_sans_spacing(ui, height), visible.len().div_ceil(columns), |ui, rows| {
            let at_end = rows.end == visible.len().div_ceil(columns);
            ui.spacing_mut().item_spacing = Vec2::new(CELL_GAP, 0.0);
            for row in rows {
                ui.horizontal(|ui| {
                    for entry in visible.iter().skip(row * columns).take(columns) {
                        let cell_action = if Bitmaps::lists(entry) {
                            let wanted = &mut wanted_bitmaps;
                            draw_thumbnail_entry(ui, bitmaps, entry, cell, wanted, CellKind::Mixed { game })
                                .map(|action| (Bitmaps::LIBRARY, action))
                        } else {
                            let wanted = &mut wanted_models;
                            draw_thumbnail_entry(ui, models, entry, cell, wanted, CellKind::Mixed { game })
                                .map(|action| (Models::LIBRARY, action))
                        };
                        if cell_action.is_some() {
                            action = cell_action;
                        }
                    }
                    let blank = ui.allocate_response(egui::vec2(ui.available_width().max(0.0), height), egui::Sense::click());
                    clear_multi_on_blank(ui, &blank);
                });
            }
            if at_end && ui.cursor().top() < ui.clip_rect().bottom() {
                let rect = egui::Rect::from_min_max(ui.cursor().min, ui.clip_rect().max);
                let blank = ui.interact(rect, ui.scope_id().with("asset_blank"), egui::Sense::click());
                clear_multi_on_blank(ui, &blank);
            }
        });
    let wanted = |keys: Vec<String>| -> Vec<TagEntry> {
        keys.into_iter()
            .filter_map(|key| visible.iter().find(|entry| entry.key == key))
            .map(|entry| (*entry).clone())
            .collect()
    };
    let (wanted_bitmaps, wanted_models) = (wanted(wanted_bitmaps), wanted(wanted_models));
    // Thumbnails twice the cell's edge, so they stay sharp on high-DPI screens.
    let edge = cell_thumbnail_edge(cell);
    queue_thumbnails::<Bitmaps>(cx, kit_index, bitmaps, wanted_bitmaps, edge);
    queue_thumbnails::<Models>(cx, kit_index, models, wanted_models, edge);
    if let Some((library, action)) = action {
        cx.send(BrowserCommand::LibraryCell {
            kit: cx.model.kits[kit_index].id,
            library,
            action,
        });
    }
}

/// The selection rows (key and name) of the assets `order` lists, built
/// again only when `order` is a new list. Built every frame, it cloned a key
/// and a name for every asset beneath the folder, on screen or not. The
/// cache holds `order` itself, so its address cannot be reused by another.
fn asset_grid_rows(
    ui: &Ui,
    pane_key: &str,
    order: &Arc<[usize]>,
    visible: &[&TagEntry],
) -> Arc<Vec<(String, String)>> {
    type Cached = (Arc<[usize]>, Arc<Vec<(String, String)>>);
    let id = egui::Id::unique(("asset_grid_rows", pane_key));
    if let Some((cached, rows)) = ui.data(|data| data.get_temp::<Cached>(id))
        && Arc::ptr_eq(&cached, order)
    {
        return rows;
    }
    let rows: Arc<Vec<(String, String)>> = Arc::new(
        visible
            .iter()
            .map(|entry| (entry.key.clone(), tag_path::name(&entry.display_path).into()))
            .collect(),
    );
    ui.data_mut(|data| data.insert_temp::<Cached>(id, (Arc::clone(order), Arc::clone(&rows))));
    rows
}

/// Where the row holding asset `index` starts: rows are `height` apart.
fn asset_grid_scroll_offset(index: usize, columns: usize, height: f32) -> f32 {
    (index / columns) as f32 * height
}

/// The row height to give `show_rows` for rows laid out `stride` apart.
///
/// `show_rows` adds the outer `ui`'s `item_spacing.y` to the height it is
/// given, but the grids lay their rows out with that spacing set to zero.
/// Given the stride as it is, egui scrolled the visible band by a few points
/// more than the rows advanced, and every row jumped each time the first
/// visible row changed.
fn row_stride_sans_spacing(ui: &Ui, stride: f32) -> f32 {
    (stride - ui.spacing().item_spacing.y).max(0.0)
}

/// One grid cell, and whatever the user asked it for. A cell that wants its
/// thumbnail adds its entry's index to `wanted`: found by key, every wanted
/// cell scanned the whole library each frame until its thumbnail landed.
fn draw_thumbnail_cell<S: ThumbnailSource>(
    ui: &mut Ui,
    library: &ThumbnailLibrary<S>,
    index: usize,
    cell: f32,
    wanted: &mut Vec<usize>,
) -> Option<CellAction> {
    let entry_index = *library.matches.get(index)?;
    // Borrowed, not cloned: the cell only reads the library.
    let entry = library.entries.get(entry_index)?;
    let mut asked = Vec::new();
    let action = draw_thumbnail_entry(ui, library, entry, cell, &mut asked, CellKind::Library);
    if !asked.is_empty() {
        wanted.push(entry_index);
    }
    action
}

/// Which grid a cell is drawn in.
#[derive(Clone, Copy)]
enum CellKind {
    /// A library tab's own grid: one group, no badge, no browser selection.
    Library,
    /// A folder tab's asset grid, which mixes bitmaps and models: each cell
    /// is badged with its group's icon in the kit's game, and selects as a
    /// browser row does.
    Mixed { game: Option<GameId> },
}

/// One cell for `entry`, from `library`'s caches, in the grid `kind` names.
fn draw_thumbnail_entry<S: ThumbnailSource>(
    ui: &mut Ui,
    library: &ThumbnailLibrary<S>,
    entry: &TagEntry,
    cell: f32,
    wanted: &mut Vec<String>,
    kind: CellKind,
) -> Option<CellAction> {
    let type_badge = match kind {
        CellKind::Library => None,
        CellKind::Mixed { game } => Some(game),
    };
    // Borrowed: every visible cell runs this every frame.
    let (key, display_path) = (entry.key.as_str(), entry.display_path.as_str());

    let frame = crate::app::ui_kit::frame_pass(ui.ctx());
    let (cached, covered) = library
        .thumbnails
        .lock()
        .ok()
        .map(|mut thumbnails| {
            thumbnails.mark_frame(frame);
            (thumbnails.get(key), thumbnails.covers(key, cell_thumbnail_edge(cell)))
        })
        .unwrap_or((None, false));
    // Not made yet, or made smaller than this cell wants: ask for it. A
    // smaller one is drawn until the new one lands, and the worker's reply
    // repaints the frame.
    if !covered && !library.pending.contains(key) {
        wanted.push(key.to_owned());
    }
    // Cached as `None` is a thumbnail that could not be made: it is done,
    // not loading, so it must not spin (and repaint) for as long as it is
    // on screen.
    let failed = matches!(cached, Some(CachedThumbnail::Failed));
    let texture = cached.and_then(CachedThumbnail::texture);

    let size = Vec2::new(cell, cell + CELL_CAPTION);
    // `click_and_drag`, so a cell is both a target to open and a source to
    // drag. The payload is the browser row's own `DraggedTagRef` — the
    // shader bitmap rows and Foundation reference cells already accept it,
    // and a shader slot already checks for the `bitm` group — so dragging a
    // thumbnail onto a reference needs nothing on the drop side.
    // The id comes from the key, never from `allocate_exact_size`'s auto
    // id: `show_rows` shifts auto ids whenever the first visible row
    // changes, which would drop a drag, a double-click or an open menu the
    // moment the grid scrolls under it.
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let id = if type_badge.is_some() {
        browser_asset_navigation_id(ui, key)
    } else {
        ui.make_persistent_id((S::ID_SALT, key))
    };
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let browser_selected = type_badge.is_some() && select_browser_tag(ui, &response, key);
    // Built when a drag starts, the only frame egui takes it: built every
    // frame, it was three paths for every visible cell.
    if response.drag_started() {
        response.dnd_set_drag_payload(DraggedTagRef::from_entry(
            entry,
            super::selection::drag_kit(ui),
        ));
    }
    let (caption, hover_hint) = (S::caption(entry), S::hover_hint(entry));
    let preview_rect = egui::Rect::from_min_size(rect.min, Vec2::splat(cell));
    let image_rect = if type_badge.is_some() {
        // Leave a visible hover band between the image and the card's border.
        if response.hovered() || response.highlighted() || response.has_focus() {
            ui.painter().rect_filled(rect,ui.visuals().widgets.hovered.corner_radius,context_menu_hover());
        }
        preview_rect.shrink(2.0)
    } else {preview_rect};
    ui.painter()
        .rect_filled(image_rect, 0.0, foundation_input());
    if response.hovered() && type_badge.is_none() {
        ui.painter()
            .rect_stroke(
                image_rect,
                0.0,
                Stroke::new(1.0_f32, foundation_blue()),
                egui::StrokeKind::Middle,
            );
    } else {
        ui.painter()
            .rect_stroke(
                image_rect,
                0.0,
                Stroke::new(1.0_f32, foundation_input_edge()),
                egui::StrokeKind::Middle,
            );
    }

    match texture {
        Some(texture) => {
            let drawn = fit_within(texture.size_vec2(), image_rect.width() - 2.0);
            let at = egui::Rect::from_center_size(image_rect.center(), drawn);
            egui::Image::new(&texture).paint_at(ui, at);
        }
        None if failed => {
            ui.painter().text(
                image_rect.center(),
                Align2::CENTER_CENTER,
                "No preview",
                FontId::proportional(11.0),
                subtle_dark(),
            );
        }
        None => {
            crate::app::shell::loading::paint_loading_rings(ui, image_rect);
        }
    }

    if let Some(game) = type_badge {
        let badge = egui::Rect::from_min_size(
            image_rect.right_bottom() - Vec2::splat(22.0),
            Vec2::splat(20.0),
        );
        ui.painter().rect_filled(badge, 2.0, foundation_input());
        paint_tag_icon_at(ui, Some(entry.group_tag), game, badge.shrink(2.0));
    }
    let name = tag_leaf_name(display_path);
    ui.painter().text(
        egui::Pos2::new(rect.center().x, preview_rect.bottom() + 8.0),
        Align2::CENTER_CENTER,
        truncate_for_cell(&name, cell),
        FontId::proportional(11.5),
        text_dark(),
    );
    ui.painter().text(
        egui::Pos2::new(rect.center().x, preview_rect.bottom() + 21.0),
        Align2::CENTER_CENTER,
        caption,
        FontId::proportional(10.0),
        subtle_dark(),
    );
    // No trailing space: the row's `item_spacing` puts the gap *between*
    // cells and none after the last one, which is what the column count
    // assumes. Adding it here too would overflow the row by one gap per
    // cell and push the rightmost column off the edge.

    // The name follows the cursor while dragging, as the browser rows do —
    // the thumbnail is left behind, so without this there is nothing to say
    // which tag is in flight.
    if response.dragged()
        && let Some(pointer) = ui.ctx().pointer_interact_pos()
    {
        egui::Area::new(ui.make_persistent_id((S::ID_SALT, "drag_preview", key)))
            .order(egui::Order::Tooltip)
            // Never in the hit-test: a fast drag can put the pointer
            // inside the stale preview, which would block the drop target.
            .interactable(false)
            .fixed_pos(pointer + Vec2::new(12.0, 12.0))
            .show(ui.ctx(), |ui| {
                ui.label(RichText::new(&name).color(text_dark()));
            });
    }

    if browser_selected {
        paint_browser_selection_border(ui, rect);
    }

    // Double-click, not click: a single click on a grid this dense is far
    // too easy to do by accident, and every open parses a tag and adds a tab.
    let mut action = response
        .double_clicked()
        .then_some(())
        .filter(|_| !ui.input(|input| input.modifiers.ctrl || input.modifiers.command || input.modifiers.shift))
        .map(|_| CellAction::Open(key.to_owned()));

    // The browser tree's own menu styling, so a right-click here looks like
    // a right-click anywhere else in Baboon.
    context_menu(&response, |ui| {
        style_tag_context_menu(ui);
        if type_badge.is_some() && multi(ui).is_some() {
            if let Some(request) = draw_multi_menu(ui) { action = Some(CellAction::BrowserAction(request)); }
            // The grid lists every asset beneath the folder: a way to the
            // one this asset is in.
            if multi(ui).is_some_and(|state| state.selection.keys.len() <= 1) {
                context_menu_separator(ui);
                if open_tag_folder_menu_item(ui) {
                    action = Some(CellAction::BrowserAction(BrowserAction::OpenTagFolder(key.to_owned())));
                }
            }
        } else if match S::MENU_ICON {
            Some(icon) => context_menu_icon_button(ui, icon, S::MENU_ITEM),
            None => context_menu_button(ui, S::MENU_ITEM),
        }
        .clicked()
        {
            action = Some(CellAction::MenuAction(key.to_owned()));
            close_menu(ui);
        }
    });

    // Suppressed while that menu is open: a tooltip would otherwise sit over
    // the item the cursor is on. Not `on_hover_text`: an egui tooltip would
    // block the drag this cell offers (`hover_tooltip_beside_pointer`).
    // Formatted only for the hovered cell.
    if !response.context_menu_opened() && response.hovered() {
        hover_tooltip_beside_pointer(ui, &response, || format!("{display_path}\n\n{hover_hint}"));
    }
    action
}

impl Baboon {
    /// Snapshot the kit's listed tags and recompute the filter, both only when
    /// something they depend on has actually changed.
    pub(in crate::app) fn refresh_thumbnail_library<S: ThumbnailSource>(
        &mut self,
        kit_index: usize,
        ctx: &egui::Context,
    ) {
        let generation = self.model.kits[kit_index].generation;
        let stale = S::library(&self.views[self.model.kits[kit_index].id]).entries_for != Some(generation);
        if stale {
            let entries: Vec<TagEntry> = self.model.kits[kit_index]
                .source
                .as_ref()
                .map(|source| source.full_entry_set())
                .unwrap_or_default()
                .iter()
                .filter(|entry| S::lists(entry))
                .cloned()
                .collect();
            let library = S::library_mut(&mut self.views[self.model.kits[kit_index].id]);
            let listed: HashSet<&str> = entries.iter().map(|entry| entry.key.as_str()).collect();
            if let Ok(mut thumbnails) = library.thumbnails.lock() {
                thumbnails.forget_unlisted(|key| listed.contains(key));
            }
            drop(listed);
            // Stat the loose files off the UI thread: up to the cache cap of
            // them, on every generation bump.
            let thumbnails = Arc::clone(&library.thumbnails);
            let repaint = ctx.clone();
            spawn_background("checking thumbnail file times", move || {
                if drop_modified_thumbnails(&thumbnails) {
                    repaint.request_repaint();
                }
            });
            library.entries = entries;
            library.entries_for = Some(generation);
            library.matched_for = None;
            // A new source gets to ask for its own scan; the flag only exists
            // to stop the request repeating every frame within one source.
            library.requested_scan = false;
        }

        // A loose kit only holds the folders the browser has expanded until the
        // full scan runs, so without this the library would show a fraction of
        // the kit and give no clue why. Asked for once, the same way the
        // browser asks when Groups view or a search needs it.
        // A finished scan of a folder with no tags also leaves the list
        // empty; asking again for that one scanned it every frame.
        let needs_scan = self.model.kits[kit_index]
            .source
            .as_ref()
            .is_some_and(|source| source.all_entries.is_empty() && !source.complete_scan)
            && !self.model.kits[kit_index].scanning_entries
            && !S::library(&self.views[self.model.kits[kit_index].id]).requested_scan;
        if needs_scan {
            S::library_mut(&mut self.views[self.model.kits[kit_index].id]).requested_scan = true;
            self.begin_scan_all_entries_in(kit_index, &ctx.clone(), "Indexing tags...");
        }

        let library = S::library_mut(&mut self.views[self.model.kits[kit_index].id]);
        if library.matched_for.as_deref() != Some(library.filter.as_str()) {
            let query = ScopedSearchQuery::new(library.filter.trim());
            library.matches = library
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| query.tags_only(entry))
                .map(|(index, _)| index)
                .collect();
            library.matched_for = Some(library.filter.clone());
        }
    }

    pub(in crate::app) fn handle_thumbnail_ready<S: ThumbnailSource>(
        &mut self,
        stamp: KitStamp,
        key: String,
        result: Result<ThumbnailImage, String>,
        modified: Option<std::time::SystemTime>,
        ctx: &egui::Context,
    ) {
        let Some(kit_index) = self.model.resolve_kit(stamp.kit) else {
            // The kit closed while this ran.
            return;
        };
        // Clear the in-flight marker before deciding whether the result is
        // stale. Returning first, as this did, left it set after any generation
        // bump that landed mid-job, so the work was never asked for again.
        let library = S::library_mut(&mut self.views[self.model.kits[kit_index].id]);
        library.pending.remove(&key);
        let edge = library.pending_edges.remove(&key).unwrap_or(0);
        if self.model.resolve_stamp(stamp).is_none() {
            // Reloaded while this ran: the thumbnail is of the old source.
            return;
        }
        // A failure is cached as `None` rather than dropped: an empty or
        // unsupported tag would otherwise be retried every frame it stays on
        // screen, which is the one way this grid could still stall.
        // `modified` was read by the worker before the decode, for a failure
        // as much as for an image: read here, a save landing during the job
        // would be recorded as already seen.
        let (texture, edge) = match result {
            Ok(image) => (
                Some(ctx.load_texture(
                    format!("{}:{key}", S::TEXTURE_PREFIX),
                    egui::ColorImage::from_rgba_unmultiplied([image.width, image.height], &image.rgba),
                    egui::TextureOptions::LINEAR,
                )),
                edge,
            ),
            Err(_) => (None, u32::MAX),
        };
        let library = S::library_mut(&mut self.views[self.model.kits[kit_index].id]);
        if let Ok(mut thumbnails) = library.thumbnails.lock() {
            thumbnails.insert_at(key, texture, edge, modified);
        }
    }
}

/// Start thumbnail jobs for `entries` that have none, up to the in-flight
/// bound.
pub(in crate::app) fn queue_thumbnails<S: ThumbnailSource>(
    cx: &Ctx,
    kit_index: usize,
    library: &mut ThumbnailLibrary<S>,
    entries: Vec<TagEntry>,
    max_edge: u32,
) {
    if entries.is_empty() {
        return;
    }
    let Some(source) = cx.model.kits[kit_index]
        .source
        .as_ref()
        .map(|source| source.source.clone())
    else {
        return;
    };
    let stamp = KitStamp {
        kit: cx.model.kits[kit_index].id,
        generation: cx.model.kits[kit_index].generation,
    };

    for entry in entries {
        let key = entry.key.clone();
        // One decoded at least this large will do; a smaller one is decoded
        // again at this size.
        let covered = library
            .thumbnails
            .lock()
            .is_ok_and(|thumbnails| thumbnails.covers(&key, max_edge));
        if covered {
            continue;
        }
        if library.pending.len() >= MAX_DECODES_IN_FLIGHT {
            break;
        }
        if !library.pending.insert(key.clone()) {
            continue;
        }
        library.pending_edges.insert(key.clone(), max_edge);

        // Through `spawn_worker` because tags have panicked the bitmap
        // decoders and the geometry parser before: a thread that panics
        // never sends, so `pending` would keep its key and one of the four
        // slots would be gone for good. Four such tags stopped the library
        // and every hover preview.
        let source = source.clone();
        let panic_key = key.clone();
        cx.spawn(
            move || {
                // Before the read, so a save during the decode leaves the
                // cached thumbnail older than the file and `revalidate` drops it.
                let modified = loose_tag_modified(&key);
                let result = S::render(&source, &entry, max_edge);
                S::message(stamp, key, result, modified)
            },
            // No time was kept from the crashed job; `None` makes the next
            // generation's check drop the failure and try once more.
            move |_| S::message(stamp, panic_key, Err(S::CRASHED.to_owned()), None),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::kits::{KitMut, tag_tree_id};

    /// A thumbnail decoded for a smaller cell does not cover a larger one, so
    /// it is decoded again; one that could not be made covers every size.
    #[test]
    fn a_thumbnail_decoded_small_does_not_cover_a_larger_cell() {
        let ctx = egui::Context::default();
        let texture = ctx.load_texture("t", egui::ColorImage::from_rgba_unmultiplied([1, 1], &[255, 255, 255, 255]), egui::TextureOptions::LINEAR);
        let mut cache = ThumbnailCache::default();
        cache.insert_at("small".to_owned(), Some(texture), cell_thumbnail_edge(MIN_CELL), None);
        assert!(cache.covers("small", cell_thumbnail_edge(MIN_CELL)));
        assert!(!cache.covers("small", cell_thumbnail_edge(MAX_CELL)));
        assert!(!cache.covers("small", HOVER_THUMBNAIL_EDGE));
        cache.insert_at("failed".to_owned(), None, 96, None);
        assert!(cache.covers("failed", HOVER_THUMBNAIL_EDGE));
        assert!(!cache.covers("missing", 1));
    }

    /// A library cell keeps its id when the widgets before it change, as they
    /// do when `show_rows` scrolls to a new first row, so a drag or an open
    /// menu on it is not dropped mid-scroll.
    #[test]
    fn a_library_cell_keeps_its_id_when_the_rows_above_it_change() {
        let library = ThumbnailLibrary::<Bitmaps>::default();
        let tag = entry("levels\\a10\\sky.bitmap", *b"bitm");
        let ctx = egui::Context::default();
        let mut expected = None;
        for leading in [0, 3] {
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                for _ in 0..leading {
                    ui.label("row");
                }
                let mut wanted = Vec::new();
                let _ = draw_thumbnail_entry(ui, &library, &tag, MIN_CELL, &mut wanted, CellKind::Library);
                expected = Some(ui.make_persistent_id((
                    <Bitmaps as ThumbnailSource>::ID_SALT,
                    &tag.key,
                )));
            });
            let id = expected.expect("the cell was drawn");
            assert!(ctx.read_response(id).is_some(), "the cell is not under its key's id after {leading} rows");
        }
    }

    /// A thumbnail stored with the time read before its decode is dropped by
    /// `revalidate` once the file is newer, so a save that lands during the
    /// decode is not hidden behind the stale image.
    #[test]
    fn a_thumbnail_decoded_before_a_save_is_dropped_on_revalidate() {
        let path = crate::core::test_kits::unique_temp_path("thumbnail-mtime.bitmap");
        std::fs::write(&path, b"before").unwrap();
        let key = format!("file:{}", path.display());
        let before = loose_tag_modified(&key);
        assert!(before.is_some());
        let mut cache = ThumbnailCache::default();
        cache.insert_at(key.clone(), None, 96, before);
        cache.revalidate(|_| true);
        assert!(cache.contains(&key), "unchanged since the read: kept");

        // The save lands after the read; the decode's time is the older one.
        let older = before.and_then(|time| time.checked_sub(std::time::Duration::from_secs(5)));
        cache.insert_at(key.clone(), None, 96, older);
        cache.revalidate(|_| true);
        assert!(!cache.contains(&key), "the file is newer than the decode: dropped");
        let _ = std::fs::remove_file(&path);
    }

    /// A failed decode is stored with the time the worker read before it
    /// ran, like an image: reading it when the result lands recorded a save
    /// made during the job as already seen, so the failure was never retried.
    #[test]
    fn a_failed_thumbnail_keeps_the_time_read_before_its_decode() {
        let path = crate::core::test_kits::unique_temp_path("thumbnail-failed.bitmap");
        std::fs::write(&path, b"after").unwrap();
        let key = format!("file:{}", path.display());
        let older = loose_tag_modified(&key)
            .and_then(|time| time.checked_sub(std::time::Duration::from_secs(5)));
        let mut app = Baboon::for_test();
        let stamp = app.model.kit_stamp();
        app.handle_thumbnail_ready::<Bitmaps>(
            stamp,
            key.clone(),
            Err("unsupported".to_owned()),
            older,
            &egui::Context::default(),
        );
        let thumbnails = Arc::clone(&app.views[app.model.kits[0].id].bitmap_browser.thumbnails);
        let stored = thumbnails.lock().unwrap().entries.get(&key).map(|thumbnail| thumbnail.modified);
        assert_eq!(stored, Some(older), "the worker's time, not the file's time now");
        assert!(drop_modified_thumbnails(&thumbnails), "the newer file drops the failure");
        assert!(!thumbnails.lock().unwrap().contains(&key));
        let _ = std::fs::remove_file(&path);
    }

    /// The worker-side check drops a thumbnail of a file saved since its
    /// decode and keeps an unchanged one and a pak tag's.
    #[test]
    fn the_file_time_check_drops_only_what_changed_since_its_decode() {
        let changed = crate::core::test_kits::unique_temp_path("thumbnail-changed.bitmap");
        let same = crate::core::test_kits::unique_temp_path("thumbnail-same.bitmap");
        std::fs::write(&changed, b"bitmap").unwrap();
        std::fs::write(&same, b"bitmap").unwrap();
        let (changed_key, same_key) = (format!("file:{}", changed.display()), format!("file:{}", same.display()));
        let mut cache = ThumbnailCache::default();
        let older = loose_tag_modified(&changed_key)
            .and_then(|time| time.checked_sub(std::time::Duration::from_secs(5)));
        cache.insert_at(changed_key.clone(), None, 96, older);
        cache.insert(same_key.clone(), None);
        cache.insert("ublock:0:pak.bitmap".to_owned(), None);
        let thumbnails = Mutex::new(cache);
        assert!(drop_modified_thumbnails(&thumbnails));
        let cache = thumbnails.lock().unwrap();
        assert!(!cache.contains(&changed_key), "saved since the decode: dropped");
        assert!(cache.contains(&same_key), "unchanged: kept");
        assert!(cache.contains("ublock:0:pak.bitmap"), "a pak tag cannot change: kept");
        drop(cache);
        let _ = std::fs::remove_file(&changed);
        let _ = std::fs::remove_file(&same);
    }

    /// Thumbnails drawn in the latest pass are never evicted, however many
    /// are on screen; older ones still go once the cap is passed.
    #[test]
    fn thumbnails_drawn_this_pass_survive_the_cap() {
        let mut cache = ThumbnailCache::default();
        for index in 0..THUMBNAIL_CACHE_CAP {
            cache.insert(format!("old{index}"), None);
        }
        cache.mark_frame(1);
        let shown = THUMBNAIL_CACHE_CAP + 20;
        for index in 0..shown {
            cache.get(&format!("new{index}"));
            cache.insert(format!("new{index}"), None);
        }
        for index in 0..shown {
            assert!(cache.contains(&format!("new{index}")), "new{index} was on screen and evicted");
        }
        assert!(!cache.contains("old0"), "what was not drawn this pass goes first");
    }

    // One grid, two libraries: each lists only its own kind of tag, searches
    // within it, and queues thumbnail jobs only for what it shows.

    fn entry(display_path: &str, group: [u8; 4]) -> TagEntry {
        TagEntry {
            key: format!("file:{display_path}"),
            display_path: display_path.to_owned(),
            group_tag: u32::from_be_bytes(group),
            // Named as a scan names it: by its game, which is its extension.
            group_name: tag_path::split_extension(display_path).map(|(_, name)| crate::core::source::intern_group_name(name)),
            location: TagEntryLocation::LooseFile(tag_path::to_relative(display_path)),
        }
    }

    /// A kit holding bitmaps, render models, a gbxmodel, and tags of neither kind.
    fn app_with_mixed_kit() -> Baboon {
        let mut entries = vec![
            entry("objects\\warthog\\warthog.render_model", *b"mode"),
            entry("objects\\ghost\\ghost.gbxmodel", *b"mod2"),
            entry("objects\\warthog\\warthog.model", *b"hlmt"),
            entry("objects\\warthog\\warthog.vehicle", *b"vehi"),
        ];
        for index in 0..40 {
            entries.push(entry(&format!("textures/grass_{index:02}.bitmap"), *b"bitm"));
        }
        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData {
            label: "mixed kit".to_owned(),
            ..LoadedSourceData::loose_for_test(PathBuf::from("<no kit root>"), entries)
        });
        app
    }

    fn listed<S: ThumbnailSource>(app: &Baboon) -> Vec<String> {
        let library = S::library(&app.views[app.model.kits[0].id]);
        library
            .matches
            .iter()
            .map(|&index| library.entries[index].display_path.clone())
            .collect()
    }

    #[test]
    fn each_library_lists_only_its_own_kind_of_tag() {
        let mut app = app_with_mixed_kit();
        let ctx = egui::Context::default();
        app.refresh_thumbnail_library::<Models>(0, &ctx);
        app.refresh_thumbnail_library::<Bitmaps>(0, &ctx);

        assert_eq!(
            listed::<Models>(&app),
            [
                "objects\\warthog\\warthog.render_model",
                "objects\\ghost\\ghost.gbxmodel"
            ],
            "render geometry only: not the .model wrapper, not the vehicle"
        );
        let bitmaps = listed::<Bitmaps>(&app);
        assert_eq!(bitmaps.len(), 40);
        assert!(bitmaps.iter().all(|path| path.ends_with(".bitmap")));
    }

    /// A kit whose complete scan found no tags is not scanned again: the
    /// empty list is the answer, not a sign the scan has yet to run.
    #[test]
    fn an_empty_kit_already_scanned_is_not_scanned_again() {
        let kit = crate::app::loose_fixture::LooseKit::new("library-empty-kit", "halo3_mcc");
        let mut app = crate::app::loose_fixture::app();
        kit.install(&mut app);
        let source = app.model.kits[0].source.as_ref().unwrap();
        assert!(source.all_entries.is_empty() && source.complete_scan);
        let ctx = egui::Context::default();
        app.refresh_thumbnail_library::<Bitmaps>(0, &ctx);
        assert!(!app.model.kits[0].scanning_entries, "an empty complete scan was asked for again");
    }

    #[test]
    fn a_search_narrows_only_its_own_library() {
        let mut app = app_with_mixed_kit();
        let ctx = egui::Context::default();
        app.views[app.model.kits[0].id].model_browser.filter = "ghost".to_owned();
        app.refresh_thumbnail_library::<Models>(0, &ctx);
        app.refresh_thumbnail_library::<Bitmaps>(0, &ctx);

        assert_eq!(listed::<Models>(&app), ["objects\\ghost\\ghost.gbxmodel"]);
        assert_eq!(
            listed::<Bitmaps>(&app).len(),
            40,
            "the other library's search is its own"
        );
    }

    /// Drawing a library queues thumbnail jobs for the cells it shows, bounded,
    /// and only for its own tags.
    fn draws_and_queues_its_own<S: ThumbnailSource>(expected_suffixes: &[&str]) {
        let mut app = app_with_mixed_kit();
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 700.0),
            )),
            ..Default::default()
        };
        let _ = crate::app::run_ui_test(&ctx, input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                app.refresh_thumbnail_library::<S>(0, &ctx);
                let kit = app.model.kits[0].id;
                draw_thumbnail_library::<S>(
                    &cx!(app, &ctx),
                    ui,
                    0,
                    S::library_mut(&mut app.views[kit]),
                );
            });
        });
        let pending = &S::library(&app.views[app.model.kits[0].id]).pending;
        assert!(!pending.is_empty(), "no thumbnail was asked for");
        assert!(pending.len() <= MAX_DECODES_IN_FLIGHT);
        assert!(
            pending
                .iter()
                .all(|key| expected_suffixes.iter().any(|suffix| key.ends_with(suffix))),
            "queued another library's tag: {pending:?}"
        );
    }

    #[test]
    fn the_bitmap_library_queues_bitmaps() {
        draws_and_queues_its_own::<Bitmaps>(&[".bitmap"]);
    }

    #[test]
    fn the_model_library_queues_models() {
        // Render geometry only: the `.model` wrapper also ends in "model".
        draws_and_queues_its_own::<Models>(&[".render_model", ".gbxmodel"]);
    }

    /// How long egui may wait before the next frame, once the bitmap library has
    /// settled with every bitmap's thumbnail either pending or failed.
    fn repaint_delay_with_thumbnails(failed: bool) -> std::time::Duration {
        let mut app = app_with_mixed_kit();
        if failed {
            let mut thumbnails = Bitmaps::library(&app.views[app.model.kits[0].id]).thumbnails.lock().unwrap();
            for index in 0..40 {
                thumbnails.insert(format!("file:textures/grass_{index:02}.bitmap"), None);
            }
        }
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 700.0),
            )),
            ..Default::default()
        };
        // egui repaints its first frames by itself, and the scrollbar fades in
        // over time that only passes if the input says so. Once both settle, the
        // frame says what the library itself asked for.
        let mut delay = std::time::Duration::ZERO;
        for frame in 0..3 {
            let input = egui::RawInput {
                time: Some(frame as f64),
                ..input.clone()
            };
            let output = crate::app::run_ui_test(&ctx, input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    app.refresh_thumbnail_library::<Bitmaps>(0, &ctx);
                    let kit = app.model.kits[0].id;
                    draw_thumbnail_library::<Bitmaps>(
                        &cx!(app, &ctx),
                        ui,
                        0,
                        Bitmaps::library_mut(&mut app.views[kit]),
                    );
                });
            });
            delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        }
        delay
    }

    /// A failed thumbnail is finished, not loading: a screen of them must not
    /// spin, or keep the whole window repainting for as long as they are shown.
    #[test]
    fn failed_thumbnails_do_not_keep_the_window_repainting() {
        let pending = repaint_delay_with_thumbnails(false);
        assert!(
            pending <= std::time::Duration::from_millis(16),
            "pending thumbnails should animate: {pending:?}"
        );
        let failed = repaint_delay_with_thumbnails(true);
        assert!(
            failed > std::time::Duration::from_secs(1),
            "failed thumbnails still repaint every {failed:?}"
        );
    }

    /// Moving a pane to another folder under the same generation and entry
    /// count must still rebuild its Groups tree, or Groups draws the empty
    /// default until something else moves the kit.
    #[test]
    fn navigating_a_pane_forgets_what_its_group_tree_was_built_for() {
        let mut pane = folder_pane();
        pane.group_tree_for = Some((7, 120));
        crate::app::shell::frame::pane_header::navigate_folder_browser(
            &mut pane,
            tag_path::to_relative(r"objects\elite"),
            "elite".into(),
        );
        assert_eq!(pane.group_tree_for, None);
    }

    /// Tags a port is waiting to select belong to the folder it landed in;
    /// moving the pane elsewhere must disarm them, or coming back later would
    /// throw the user's selection away for the port's.
    #[test]
    fn navigating_a_pane_away_forgets_the_tags_waiting_to_be_selected() {
        let mut pane = folder_pane();
        pane.select_when_listed = Some(HashSet::from(["file:objects/brute/brute.biped".to_owned()]));
        crate::app::shell::frame::pane_header::navigate_folder_browser(
            &mut pane,
            tag_path::to_relative(r"objects\elite"),
            "elite".into(),
        );
        assert_eq!(pane.select_when_listed, None);
    }

    fn folder_pane() -> FolderBrowserState {
        FolderBrowserState {
            mode: BrowserMode::Folders,
            cached_generation: 0,
            cached_source_len: 0,
            assets_view: true,
            ..FolderBrowserState::new(
                tag_path::to_relative(r"objects\brute"),
                "brute".into(),
                BrowserSort::Name,
                BrowserSearchScope::default(),
            )
        }
    }

    fn loose_entry(path: &str, group: [u8; 4]) -> TagEntry {
        TagEntry {
            key: path.into(),
            display_path: path.into(),
            group_tag: u32::from_be_bytes(group),
            group_name: tag_path::split_extension(path).map(|(_, name)| crate::core::source::intern_group_name(name)),
            location: TagEntryLocation::LooseFile(tag_path::to_relative(path)),
        }
    }

    /// Scroll offsets must put their targets in the virtualized row range.
    #[test]
    fn asset_grid_scroll_targets_are_drawn_even_far_down_the_folder() {
        for target in [10, 100, 300, 1000] {
            let ctx = egui::Context::default();
            ctx.set_global_style(foundation_style());
            let mut drawn = false;
            for _ in 0..3 {
                crate::app::run_ui_test(&ctx, egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 600.0))),
                    ..Default::default()
                }, |ui| {
                    let offset = asset_grid_scroll_offset(target * 4, 4, 66.0);
                    ScrollArea::vertical().vertical_scroll_offset(offset).show_rows(ui, row_stride_sans_spacing(ui, 66.0), 1200, |_, rows| {
                        drawn = rows.contains(&target);
                    });
                });
            }
            assert!(drawn, "target row {target} must enter the virtualized range");
        }
    }

    /// The Asset Browser's order is worked out once per set of entries,
    /// folder, sort and asset kinds, and again when any of them changes.
    #[test]
    fn the_asset_order_is_kept_until_its_inputs_change() {
        let entries = vec![
            loose_entry("objects\\brute\\zeta.bitmap", *b"bitm"),
            loose_entry("objects\\brute\\alpha.bitmap", *b"bitm"),
            loose_entry("objects\\other\\beta.bitmap", *b"bitm"),
        ];
        let ctx = egui::Context::default();
        let mut pane = folder_pane();
        let mut orders = Vec::new();
        let mut order = |pane: &FolderBrowserState, signature| {
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                orders.push(asset_grid_order(ui, KitId(0), "pane", pane, &entries, signature));
            });
            orders.last().unwrap().clone()
        };
        let first = order(&pane, Some(1));
        assert_eq!(*first, [1, 0], "beneath the folder, by name");
        assert!(std::sync::Arc::ptr_eq(&first, &order(&pane, Some(1))), "kept");
        pane.sort = BrowserSort::Natural;
        assert_eq!(*order(&pane, Some(1)), [0, 1], "a new sort orders again");
        assert!(!std::sync::Arc::ptr_eq(&order(&pane, None), &order(&pane, None)), "nothing kept without a signature");

        // Another kit's grid on the same folder keeps its own order rather
        // than replacing this one's every frame.
        let grid = |kit: KitId, signature| {
            let mut out = None;
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                out = Some(asset_grid_order(ui, kit, "pane", &pane, &entries, signature));
            });
            out.unwrap()
        };
        let mine = grid(KitId(0), Some(7));
        let _theirs = grid(KitId(1), Some(8));
        assert!(std::sync::Arc::ptr_eq(&mine, &grid(KitId(0), Some(7))), "still this kit's");
    }

    /// The Asset Browser grid shows only what is beneath its folder, of the
    /// types ticked, and queues a thumbnail for each through its own library.
    #[test]
    fn mixed_grid_is_folder_scoped_and_type_filters_work() {
        let entries = vec![
            loose_entry("objects\\brute\\grass.bitmap", *b"bitm"),
            loose_entry("objects\\brute\\nested\\brute.render_model", *b"mode"),
            loose_entry("objects\\brute\\brute.biped", *b"bipd"),
            loose_entry("objects\\brute_other\\other.bitmap", *b"bitm"),
        ];
        for (bitmap, model, expected_bitmaps, expected_models) in [
            (true, true, 1, 1),
            (true, false, 1, 0),
            (false, true, 0, 1),
            (false, false, 0, 0),
        ] {
            let mut app = Baboon::for_test();
            app.install_loaded_source(LoadedSourceData {
                label: "brute".to_owned(),
                ..LoadedSourceData::loose_for_test(PathBuf::from("<no kit root>"), entries.clone())
            });
            let ctx = egui::Context::default();
            let mut pane = folder_pane();
            pane.asset_bitmaps = bitmap;
            pane.asset_models = model;
            let kit = app.model.kits[0].id;
            let _ = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(900.0, 500.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let view = &mut app.views[kit];
                        draw_folder_asset_grid(
                            &cx!(app, &ctx),
                            ui,
                            0,
                            "test",
                            &pane,
                            AssetGridRows { entries: &entries, signature: None },
                            AssetLibraries {
                                bitmaps: &mut view.bitmap_browser,
                                models: &mut view.model_browser,
                            },
                        );
                    });
                },
            );
            let view = &app.views[kit];
            let queued: Vec<&String> =
                view.bitmap_browser.pending.iter().chain(&view.model_browser.pending).collect();
            assert_eq!(view.bitmap_browser.pending.len(), expected_bitmaps);
            assert_eq!(view.model_browser.pending.len(), expected_models);
            assert!(
                queued.iter().all(|key| key.contains("objects\\brute\\")),
                "queued outside the folder: {queued:?}"
            );
        }
    }

    #[test]
    fn folder_grid_search_uses_the_same_scoped_cache_as_the_tree() {
        let mut pane = folder_pane();
        let entries = vec![
            loose_entry("objects\\brute\\grass.bitmap", *b"bitm"),
            loose_entry("objects\\brute\\brute.render_model", *b"mode"),
            loose_entry("objects\\elite\\grass.bitmap", *b"bitm"),
        ];
        let keywords =
            std::collections::BTreeMap::from([(entries[0].key.clone(), vec!["wip".into()])]);
        pane.search_scope = BrowserSearchScope {
            tags: false,
            folders: false,
            keywords: true,
        };
        crate::app::browser::filter::tests::search_until_published(
            &mut pane.filter_cache,
            1,
            &Arc::new(entries.clone()),
            ScopedSearch {
                query: "wip",
                groups: false,
                folder: &pane.rel_path,
                root: None,
                scope: pane.search_scope,
            },
            &Arc::new(keywords),
        );
        assert_eq!(pane.filter_cache.entries.len(), 1);
        assert_eq!(pane.filter_cache.entries[0].key, entries[0].key);
    }

    /// Without eviction this cache is the tag editor's unbounded one with extra
    /// steps, and a scroll through a big kit ends in GPU memory exhaustion.
    #[test]
    fn the_thumbnail_cache_evicts_a_batch_once_it_passes_its_cap() {
        let mut cache = ThumbnailCache::default();
        for index in 0..THUMBNAIL_CACHE_CAP {
            cache.insert(format!("key{index}"), None);
        }
        assert_eq!(cache.entries.len(), THUMBNAIL_CACHE_CAP);

        cache.insert("one-too-many".to_owned(), None);
        assert_eq!(
            cache.entries.len(),
            THUMBNAIL_CACHE_CAP + 1 - THUMBNAIL_EVICT_BATCH,
            "passing the cap should drop a batch, not a single entry"
        );
        assert!(
            cache.contains("one-too-many"),
            "the entry that triggered eviction is the newest and must survive"
        );
    }

    /// Recency is what the eviction reads, and drawing a cell is what refreshes it.
    /// An entry the user is still looking at must outlive one they scrolled past.
    #[test]
    fn a_thumbnail_drawn_recently_outlives_one_that_was_not() {
        let mut cache = ThumbnailCache::default();
        cache.insert("old".to_owned(), None);
        for index in 0..THUMBNAIL_CACHE_CAP - 1 {
            cache.insert(format!("key{index}"), None);
        }
        // Touch it, as drawing its cell would.
        assert!(cache.get("old").is_some());
        cache.insert("newest".to_owned(), None);

        assert!(
            cache.contains("old"),
            "a thumbnail touched after insertion must not be evicted as the oldest"
        );
    }

    /// A failed decode is cached as `None` rather than dropped. Retrying an empty
    /// or unsupported bitmap on every frame it stays on screen is the one way this
    /// grid could still stall.
    #[test]
    fn a_failed_decode_is_remembered_so_it_is_not_retried_every_frame() {
        let mut cache = ThumbnailCache::default();
        cache.insert("broken".to_owned(), None);
        assert!(cache.contains("broken"));
        assert!(matches!(cache.get("broken"), Some(CachedThumbnail::Failed)));
    }

    /// The width every column actually occupies, laid out end to end.
    ///
    /// `n` cells and the `n - 1` gaps between them — no trailing gap, because the
    /// row's `item_spacing` puts the gap *between* cells only.
    fn row_width(columns: usize, cell: f32) -> f32 {
        columns as f32 * cell + (columns.saturating_sub(1)) as f32 * CELL_GAP
    }

    /// The rightmost thumbnail was drawn half off the edge of the pane.
    ///
    /// Two errors compounded: the trailing gap after the last cell was counted as
    /// usable space, and egui's own `item_spacing` was added between cells on top
    /// of the gap. Both round the column count up, and on a wide window — 2560px at
    /// default scale, where a dozen columns fit — the accumulated overflow is most
    /// of a cell.
    ///
    /// The invariant is simply that what is drawn fits in what was measured, so
    /// that is what this asserts, across the whole slider range and a spread of
    /// realistic pane widths.
    #[test]
    fn the_rightmost_column_always_fits_inside_the_pane() {
        for usable in [
            320.0, 640.0, 800.0, 1024.0, 1280.0, 1600.0, 1920.0, 2304.0, 2560.0, 3440.0,
        ] {
            for cell in [MIN_CELL, 64.0, DEFAULT_CELL, 128.0, 192.0, MAX_CELL] {
                let columns = grid_columns(usable, cell);
                assert!(
                    row_width(columns, cell) <= usable,
                    "{columns} cells of {cell}px overflow a {usable}px pane by {}px",
                    row_width(columns, cell) - usable
                );
                // And it must not be needlessly conservative either — one more
                // column has to genuinely not fit, or the grid wastes a column.
                assert!(
                    row_width(columns + 1, cell) > usable,
                    "another {cell}px cell would still have fitted in {usable}px"
                );
            }
        }
    }

    /// A pane narrower than one thumbnail still shows one, clipped, rather than
    /// dividing by zero into an empty grid.
    #[test]
    fn a_pane_too_narrow_for_one_thumbnail_still_shows_one() {
        assert_eq!(grid_columns(10.0, MAX_CELL), 1);
        assert_eq!(grid_columns(0.0, DEFAULT_CELL), 1);
    }

    /// Exactly-fitting widths are where an off-by-one hides: `n` cells plus their
    /// gaps landing precisely on the pane edge must count as fitting.
    #[test]
    fn a_row_that_fits_exactly_counts_as_fitting() {
        for columns in [1usize, 2, 5, 12] {
            let exact = row_width(columns, DEFAULT_CELL);
            assert_eq!(
                grid_columns(exact, DEFAULT_CELL),
                columns,
                "{columns} cells filling {exact}px exactly"
            );
            // One point short, and the last one has to be given up.
            assert_eq!(
                grid_columns(exact - 1.0, DEFAULT_CELL),
                columns.saturating_sub(1).max(1)
            );
        }
    }

    /// Double-clicking a thumbnail loaded the tag and never showed a tab.
    ///
    /// The grid draws inside `tree.ui`, and `draw_tag_tiles` has moved the kit's
    /// `tag_tree` out for the duration — so opening a pane from in there writes it
    /// into the placeholder that is thrown away when the real tree goes back. The
    /// tag loaded, which is why the status line said so, and the tab never
    /// appeared. A cell's open is therefore a command, which runs once drawing is
    /// over and the tree is back.
    #[test]
    fn opening_a_bitmap_must_wait_until_the_tag_tree_is_back() {
        const KEY: &str = "file:bitmaps/field_grass";

        // What the draw does: take the tree, walk it, put it back.
        let mut kit = Kit::empty(KitId(1), TagNameIndex::default());
        let mut view = KitView::for_test(&kit);
        let taken = std::mem::replace(
            view.tag_trees.home_tree_mut(),
            egui_tiles::Tree::empty(tag_tree_id(kit.id, crate::app::shell::WindowId(0))),
        );

        // The bug: opening during the walk lands in the placeholder.
        KitMut::new(&mut kit, &mut view).open_tag_pane(KEY);
        *view.tag_trees.home_tree_mut() = taken;
        KitMut::new(&mut kit, &mut view).sync_open_tabs();
        assert!(
            kit.open_tabs.is_empty(),
            "a pane opened during the walk cannot survive the tree being restored"
        );

        // The fix: the cell sends its open during the walk, and the frame applies
        // it once the tree is back.
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        let taken = std::mem::replace(
            app.views[kit].tag_trees.home_tree_mut(),
            egui_tiles::Tree::empty(tag_tree_id(kit, crate::app::shell::WindowId(0))),
        );
        app.commands.send(BrowserCommand::LibraryCell {
            kit,
            library: Library::Bitmaps,
            action: CellAction::Open(KEY.to_owned()),
        });
        *app.views[kit].tag_trees.home_tree_mut() = taken;
        app.apply_commands(&egui::Context::default());

        assert_eq!(app.model.kits[0].open_tabs, vec![KEY.to_owned()]);
        assert_eq!(app.model.kits[0].selected_key.as_deref(), Some(KEY));
    }

    /// A thumbnail that lands after a generation bump is dropped, but its key
    /// must leave `pending`: it used to stay, and four such keys stopped every
    /// further decode for the kit.
    #[test]
    fn a_stale_thumbnail_still_frees_its_decode_slot() {
        let mut app = Baboon::for_test();
        let stamp = app.model.kit_stamp();
        app.views[app.model.kits[0].id]
            .bitmap_browser
            .pending
            .insert("file:a.bitmap".to_owned());
        app.model.kits[0].generation = app.model.kits[0].generation.wrapping_add(1);

        app.handle_thumbnail_ready::<Bitmaps>(
            stamp,
            "file:a.bitmap".to_owned(),
            Err("stale".to_owned()),
            None,
            &egui::Context::default(),
        );

        assert!(app.views[app.model.kits[0].id].bitmap_browser.pending.is_empty());
        let cached = app.views[app.model.kits[0].id]
            .bitmap_browser
            .thumbnails
            .lock()
            .unwrap()
            .contains("file:a.bitmap");
        assert!(!cached, "the stale result itself is not kept");
    }

    /// A generation bump keeps the thumbnails that are still right: listed
    /// and unmodified. Everything used to be thrown away and decoded again.
    #[test]
    fn a_generation_bump_keeps_thumbnails_that_are_still_right() {
        let guard = crate::core::test_kits::guarded_temp_dir("thumb-revalidate");
        let root = guard.path().to_path_buf();
        let set_time = |path: &Path, seconds: u64| {
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds))
                .unwrap();
        };
        let (same, changed, gone) = (
            root.join("same.bitmap"),
            root.join("changed.bitmap"),
            root.join("gone.bitmap"),
        );
        for path in [&same, &changed, &gone] {
            std::fs::write(path, b"bitmap").unwrap();
            set_time(path, 1_000_000);
        }
        let key = |path: &Path| file_entry_key(path);
        let mut cache = ThumbnailCache::default();
        for listed in [
            key(&same),
            key(&changed),
            key(&gone),
            "ublock:0:pak.bitmap".to_owned(),
        ] {
            cache.insert(listed, None);
        }
        set_time(&changed, 2_000_000);

        let listed = [key(&same), key(&changed), "ublock:0:pak.bitmap".to_owned()];
        cache.revalidate(|candidate| listed.iter().any(|key| key == candidate));

        assert!(cache.contains(&key(&same)), "unchanged: kept");
        assert!(
            !cache.contains(&key(&changed)),
            "modified since it was decoded: dropped"
        );
        assert!(!cache.contains(&key(&gone)), "no longer listed: dropped");
        assert!(
            cache.contains("ublock:0:pak.bitmap"),
            "a pak tag cannot change: kept"
        );
    }
}
