//! The thumbnail libraries: a kit's tags of one kind as a searchable grid.
//! It owns what the Bitmap Library and the Model Library share: their state,
//! the cell metrics and grid arithmetic, the toolbar and the cells. The
//! pictures in the cells are the app's (`thumbnails`). What differs between
//! the two — which tags are listed, which kind of picture they have, and what
//! a cell's menu offers — is a [`ThumbnailSource`], implemented in
//! `bitmap_browser` and `model_browser`.

use super::*;
use std::cell::RefCell;
use std::marker::PhantomData;
use blam_sim::tag_files::TagKit;
use blam_tags::TagKey;
use crate::core::source::store::tag_key;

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
    /// The one item a cell's right-click menu offers. Choosing it sends
    /// [`CellAction::MenuAction`].
    const MENU_ITEM: &'static str;
    /// The icon leading [`Self::MENU_ITEM`], if it has one.
    const MENU_ICON: Option<ButtonIcon>;
    /// Which library this is, for the commands its cells send.
    const LIBRARY: Library;
    /// What a picture of one of its tags is made of.
    const KIND: ThumbnailKind;

    fn library(view: &KitView) -> &ThumbnailLibrary<Self>;
    fn library_mut(view: &mut KitView) -> &mut ThumbnailLibrary<Self>;
    /// Whether the library lists this tag.
    fn lists(entry: &TagEntry) -> bool;
    /// The group line under a cell's name.
    fn caption(entry: &TagEntry) -> &'static str;
    /// A cell's hover text, after its path.
    fn hover_hint(entry: &TagEntry) -> &'static str;
}

/// One kit's thumbnail library of one kind: its list, search and cell size.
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
    /// What the store calls each tag drawn so far, by entry key: spelling a
    /// name out for every cell of every frame would be most of a cell's cost.
    names: RefCell<HashMap<String, TagKey>>,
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
            names: RefCell::default(),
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

    /// What `tags` calls the tag at `entry`.
    fn tag_key(&self, tags: &TagKit, entry: &TagEntry) -> TagKey {
        // The kit's source may have been replaced since.
        if let Some(known) = self.names.borrow().get(&entry.key).filter(|known| known.store == tags.store().id()) {
            return known.clone();
        }
        let key = tag_key(tags, entry);
        self.names.borrow_mut().insert(entry.key.clone(), key.clone());
        key
    }
}

/// Where a grid's cells get their pictures: the app's thumbnails, and the
/// reader of the grid's kit, if it has a source.
#[derive(Clone, Copy)]
struct CellPictures<'a> {
    thumbnails: &'a Thumbnails,
    tags: Option<&'a TagKit>,
}

impl<'a> CellPictures<'a> {
    /// For a grid of kit `kit_index`, drawn now.
    fn begin(cx: &Ctx<'a>, ui: &Ui, kit_index: usize) -> Self {
        cx.thumbnails.begin_pass(crate::app::ui_kit::frame_pass(ui.ctx()));
        Self {
            thumbnails: cx.thumbnails,
            tags: cx.model.kits[kit_index].source.as_ref().map(|source| &source.tags),
        }
    }

    /// `entry`'s picture for a cell `cell` points wide.
    fn of<S: ThumbnailSource>(&self, library: &ThumbnailLibrary<S>, entry: &TagEntry, cell: f32) -> ThumbnailState {
        let Some(tags) = self.tags else { return ThumbnailState::Loading };
        self.thumbnails.get(tags, &library.tag_key(tags, entry), S::KIND, cell_thumbnail_edge(cell))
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
    library: &ThumbnailLibrary<S>,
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
    // lays out the thirty on screen and asks for pictures of those alone.
    let mut action: Option<CellAction> = None;
    let pictures = CellPictures::begin(cx, ui, kit_index);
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
                        if let Some(requested) = draw_thumbnail_cell::<S>(ui, pictures, library, index, cell) {
                            action = Some(requested);
                        }
                    }
                });
                ui.add_space(CELL_GAP);
            }
        });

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
    let prefix = crate::core::source::folder_prefix(&pane.rel_path);
    let mut order: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            ((pane.asset_bitmaps && Bitmaps::lists(entry)) || (pane.asset_models && Models::lists(entry)))
                && crate::core::source::entry_beneath_prefix(entry, &prefix)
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

/// A mixed folder grid using the same cells, pictures and commands as the
/// standalone bitmap and model libraries: a folder pane's Asset Browser.
/// The entries a folder's Asset Browser lays out, and the signature of the
/// result set they are (see [`FilterCache::signature`]), which keys the
/// grid's cached order; `None` while a search is still answering.
#[derive(Clone, Copy)]
pub(in crate::app) struct AssetGridRows<'a> {
    pub(in crate::app) entries: &'a [TagEntry],
    pub(in crate::app) signature: Option<u64>,
}

/// The kit's two thumbnail libraries, whose cells a folder's Asset Browser
/// shares.
#[derive(Clone, Copy)]
pub(in crate::app) struct AssetLibraries<'a> {
    pub(in crate::app) bitmaps: &'a ThumbnailLibrary<Bitmaps>,
    pub(in crate::app) models: &'a ThumbnailLibrary<Models>,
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
    let kit = cx.model.kits[kit_index].id;
    let order = asset_grid_order(ui, kit, pane_key, pane, entries, entries_signature);
    // In place, and pruned only when the rows are a new list: cloning the
    // selection out and publishing it again cost a copy of every selected
    // key, and the prune a set of every row, each frame.
    let rows = asset_grid_rows(ui, kit, pane_key, &order, entries);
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
    if order.is_empty() {
        ui.label(RichText::new("No matching assets in this folder").color(subtle_dark()));
        return;
    }
    let mut action = None;
    let pictures = CellPictures::begin(cx, ui, kit_index);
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
        for &index in order.iter() {
            let entry = &entries[index];
            register_browser_navigation(ui, &entry.key, browser_asset_navigation_id(ui, &entry.key));
            register_browser_name(ui,&entry.key,tag_path::name(&entry.display_path));
        }
    }
    let mut scroll = ScrollArea::vertical().id_salt(("folder_assets", pane_key)).auto_shrink([false, false]);
    if let Some((key, _)) = browser_navigation_target(ui)
        && let Some(index) = order.iter().position(|&index| entries[index].key == key)
    {
        scroll = scroll.vertical_scroll_offset(asset_grid_scroll_offset(index, columns, height));
    }
    let row_count = order.len().div_ceil(columns);
    scroll
        .show_rows(ui, row_stride_sans_spacing(ui, height), row_count, |ui, rows| {
            let at_end = rows.end == row_count;
            ui.spacing_mut().item_spacing = Vec2::new(CELL_GAP, 0.0);
            for row in rows {
                ui.horizontal(|ui| {
                    let start = row * columns;
                    let end = (start + columns).min(order.len());
                    for &index in &order[start..end] {
                        let entry = &entries[index];
                        let cell_action = if Bitmaps::lists(entry) {
                            draw_thumbnail_entry(ui, pictures, bitmaps, entry, cell, CellKind::Mixed { game })
                                .map(|action| (Bitmaps::LIBRARY, action))
                        } else {
                            draw_thumbnail_entry(ui, pictures, models, entry, cell, CellKind::Mixed { game })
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
    kit: KitId,
    pane_key: &str,
    order: &Arc<[usize]>,
    entries: &[TagEntry],
) -> Arc<Vec<(String, String)>> {
    type Cached = (Arc<[usize]>, Arc<Vec<(String, String)>>);
    let id = egui::Id::unique(("asset_grid_rows", kit, pane_key));
    if let Some((cached, rows)) = ui.data(|data| data.get_temp::<Cached>(id))
        && Arc::ptr_eq(&cached, order)
    {
        return rows;
    }
    let rows: Arc<Vec<(String, String)>> = Arc::new(
        order
            .iter()
            .map(|&index| {
                let entry = &entries[index];
                (entry.key.clone(), tag_path::name(&entry.display_path).into())
            })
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

/// One grid cell, and whatever the user asked it for.
fn draw_thumbnail_cell<S: ThumbnailSource>(
    ui: &mut Ui,
    pictures: CellPictures<'_>,
    library: &ThumbnailLibrary<S>,
    index: usize,
    cell: f32,
) -> Option<CellAction> {
    // Borrowed, not cloned: the cell only reads the library.
    let entry = library.entries.get(*library.matches.get(index)?)?;
    draw_thumbnail_entry(ui, pictures, library, entry, cell, CellKind::Library)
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

/// One cell for `entry`, in the grid `kind` names.
fn draw_thumbnail_entry<S: ThumbnailSource>(
    ui: &mut Ui,
    pictures: CellPictures<'_>,
    library: &ThumbnailLibrary<S>,
    entry: &TagEntry,
    cell: f32,
    kind: CellKind,
) -> Option<CellAction> {
    let type_badge = match kind {
        CellKind::Library => None,
        CellKind::Mixed { game } => Some(game),
    };
    // Borrowed: every visible cell runs this every frame.
    let (key, display_path) = (entry.key.as_str(), entry.display_path.as_str());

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

    match pictures.of(library, entry, cell) {
        ThumbnailState::Ready(texture) => {
            let drawn = fit_within(texture.resolution_vec2(), image_rect.width() - 2.0);
            let at = egui::Rect::from_center_size(image_rect.center(), drawn);
            egui::Image::new(&texture).paint_at(ui, at);
        }
        // Done, not loading: it must not spin, and repaint, for as long as
        // it is on screen.
        ThumbnailState::Failed => {
            ui.painter().text(
                image_rect.center(),
                Align2::CENTER_CENTER,
                "No preview",
                FontId::proportional(11.0),
                subtle_dark(),
            );
        }
        ThumbnailState::Loading => {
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
            library.entries = entries;
            // Those of tags that are gone go with them.
            library.names.get_mut().clear();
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::kits::{KitMut, tag_tree_id};

    /// A library cell keeps its id when the widgets before it change, as they
    /// do when `show_rows` scrolls to a new first row, so a drag or an open
    /// menu on it is not dropped mid-scroll.
    #[test]
    fn a_library_cell_keeps_its_id_when_the_rows_above_it_change() {
        let library = ThumbnailLibrary::<Bitmaps>::default();
        let tag = entry("levels\\a10\\sky.bitmap", *b"bitm");
        let ctx = egui::Context::default();
        let thumbnails = Thumbnails::new(&ctx);
        let pictures = CellPictures { thumbnails: &thumbnails, tags: None };
        let mut expected = None;
        for leading in [0, 3] {
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                for _ in 0..leading {
                    ui.label("row");
                }
                let _ = draw_thumbnail_entry(ui, pictures, &library, &tag, MIN_CELL, CellKind::Library);
                expected = Some(ui.make_persistent_id((
                    <Bitmaps as ThumbnailSource>::ID_SALT,
                    &tag.key,
                )));
            });
            let id = expected.expect("the cell was drawn");
            assert!(ctx.read_response(id).is_some(), "the cell is not under its key's id after {leading} rows");
        }
    }

    // One grid, two libraries: each lists only its own kind of tag, searches
    // within it, and asks for pictures only of what it shows.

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

    /// What the store calls each of the first kit's `entries` that `wanted`
    /// picks, in its order.
    fn tag_keys(app: &Baboon, entries: &[TagEntry], wanted: impl Fn(&TagEntry) -> bool) -> Vec<TagKey> {
        let tags = &app.model.kits[0].source.as_ref().unwrap().tags;
        let mut keys: Vec<TagKey> =
            entries.iter().filter(|entry| wanted(entry)).map(|entry| tag_key(tags, entry)).collect();
        keys.sort();
        keys
    }

    /// Drawing a library asks for pictures of the cells it shows, all of them
    /// of its own tags.
    fn draws_and_asks_for_its_own<S: ThumbnailSource>() {
        let mut app = app_with_mixed_kit();
        app.thumbnails.hold();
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
        let entries = app.model.kits[0].source.as_ref().unwrap().full_entry_set();
        let own = tag_keys(&app, entries, S::lists);
        let asked = app.thumbnails.asked();
        assert!(!asked.is_empty(), "no picture was asked for");
        assert!(
            asked.iter().all(|(key, kind)| *kind == S::KIND && own.contains(key)),
            "asked for another library's tag: {asked:?}"
        );
    }

    #[test]
    fn the_bitmap_library_asks_for_bitmaps() {
        draws_and_asks_for_its_own::<Bitmaps>();
    }

    #[test]
    fn the_model_library_asks_for_models() {
        // Render geometry only: the `.model` wrapper also ends in "model".
        draws_and_asks_for_its_own::<Models>();
    }

    /// How long egui may wait before the next frame, once the bitmap library has
    /// settled with every bitmap's thumbnail either loading or failed.
    fn repaint_delay_with_thumbnails(failed: bool) -> std::time::Duration {
        let mut app = app_with_mixed_kit();
        app.thumbnails.hold();
        if failed {
            let entries = app.model.kits[0].source.as_ref().unwrap().full_entry_set();
            for key in tag_keys(&app, entries, Bitmaps::lists) {
                app.thumbnails.land(&key, ThumbnailKind::Bitmap, cell_thumbnail_edge(DEFAULT_CELL), None);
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
        let loading = repaint_delay_with_thumbnails(false);
        assert!(
            loading <= std::time::Duration::from_secs(1),
            "loading thumbnails should animate: {loading:?}"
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

    #[test]
    fn asset_order_splits_the_folder_once_only_on_a_cache_miss() {
        let entries: Vec<_> = (0..200)
            .map(|index| loose_entry(&format!("objects\\brute\\{index}.bitmap"), *b"bitm"))
            .collect();
        let ctx = egui::Context::default();
        let pane = folder_pane();
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            let before = crate::core::source::folder_splits();
            let first = asset_grid_order(ui, KitId(0), "counted", &pane, &entries, Some(1));
            assert_eq!(first.len(), entries.len());
            assert_eq!(crate::core::source::folder_splits() - before, 1);
            let again = asset_grid_order(ui, KitId(0), "counted", &pane, &entries, Some(1));
            assert!(Arc::ptr_eq(&first, &again));
            assert_eq!(crate::core::source::folder_splits() - before, 1);
        });
    }

    #[test]
    fn asset_selection_rows_follow_sorted_indices_and_cache_per_kit() {
        let ctx = egui::Context::default();
        let first = [loose_entry(r"objects\other\skip.bitmap", *b"bitm"),
                     loose_entry(r"objects\brute\first.bitmap", *b"bitm"),
                     loose_entry(r"objects\brute\second.bitmap", *b"bitm")];
        let second = [loose_entry(r"objects\brute\another.bitmap", *b"bitm")];
        let first_order: Arc<[usize]> = Arc::from([2, 1]);
        let second_order: Arc<[usize]> = Arc::from([0]);
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            let mine = asset_grid_rows(ui, KitId(0), "selected", &first_order, &first);
            let theirs = asset_grid_rows(ui, KitId(1), "selected", &second_order, &second);
            assert_eq!(mine.iter().map(|row| row.0.as_str()).collect::<Vec<_>>(),
                [first[2].key.as_str(), first[1].key.as_str()]);
            assert_eq!(theirs[0].0, second[0].key);
            let again = asset_grid_rows(ui, KitId(0), "selected", &first_order, &first);
            assert!(Arc::ptr_eq(&mine, &again));
        });
    }

    /// The Asset Browser grid shows only what is beneath its folder, of the
    /// types ticked, and asks for a picture of each, of its own kind.
    #[test]
    fn mixed_grid_is_folder_scoped_and_type_filters_work() {
        let entries = vec![
            loose_entry("objects\\brute\\grass.bitmap", *b"bitm"),
            loose_entry("objects\\brute\\nested\\brute.render_model", *b"mode"),
            loose_entry("objects\\brute\\brute.biped", *b"bipd"),
            loose_entry("objects\\brute_other\\other.bitmap", *b"bitm"),
        ];
        for (bitmap, model) in [(true, true), (true, false), (false, true), (false, false)] {
            let mut app = Baboon::for_test();
            app.install_loaded_source(LoadedSourceData {
                label: "brute".to_owned(),
                ..LoadedSourceData::loose_for_test(PathBuf::from("<no kit root>"), entries.clone())
            });
            app.thumbnails.hold();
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
                        let view = &app.views[kit];
                        draw_folder_asset_grid(
                            &cx!(app, &ctx),
                            ui,
                            0,
                            "test",
                            &pane,
                            AssetGridRows { entries: &entries, signature: None },
                            AssetLibraries {
                                bitmaps: &view.bitmap_browser,
                                models: &view.model_browser,
                            },
                        );
                    });
                },
            );
            let beneath = tag_keys(&app, &entries, |entry| {
                (bitmap && entry.key == "objects\\brute\\grass.bitmap")
                    || (model && entry.key == "objects\\brute\\nested\\brute.render_model")
            });
            let asked = app.thumbnails.asked();
            let kind_of = |key: &TagKey| {
                if key.group == u32::from_be_bytes(*b"bitm") { ThumbnailKind::Bitmap } else { ThumbnailKind::Model }
            };
            assert!(asked.iter().all(|(key, kind)| *kind == kind_of(key)), "{asked:?}");
            assert_eq!(asked.into_iter().map(|(key, _)| key).collect::<Vec<_>>(), beneath);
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
}
