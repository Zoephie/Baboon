//! Explorer columns and sibling sorting, scoped to docked folder pages.
use super::*;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum FolderColumn {
    Name,
    Modified,
    Size,
    Keywords,
}
impl FolderColumn {
    fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Modified => "Date Modified",
            Self::Size => "Size",
            Self::Keywords => "Keywords",
        }
    }
    /// The narrowest a column goes: wide enough for its widest value (a
    /// date, a size in KB) with the cell's padding, or its heading.
    fn minimum(self) -> f32 {
        match self {
            Self::Name => 160.0,
            Self::Modified => 116.0,
            Self::Size => 72.0,
            Self::Keywords => 90.0,
        }
    }
}

#[derive(Clone)]
pub(in crate::app) struct FolderTableLayout {
    columns: Vec<(FolderColumn, f32)>,
    sort: Option<(FolderColumn, bool)>, // true = descending
    initialized: bool,
    /// The pane width the columns were last fitted to.
    fitted_to: Option<f32>,
}
impl Default for FolderTableLayout {
    fn default() -> Self {
        Self {
            // Sized to fit a folder tab split in two without scrolling;
            // a wider pane stretches them when it first opens.
            columns: vec![
                (FolderColumn::Name, 220.0),
                (FolderColumn::Modified, 124.0),
                (FolderColumn::Size, 76.0),
                (FolderColumn::Keywords, 130.0),
            ],
            sort: None,
            initialized: false,
            fitted_to: None,
        }
    }
}
impl FolderTableLayout {
    pub(in crate::app) fn has_sort(&self) -> bool {
        self.sort.is_some()
    }
    pub(in crate::app) fn clear_sort(&mut self) {
        self.sort = None;
    }
    /// Fit the columns to a pane `available` wide, before its table draws.
    /// The first time they are scaled to fill it; after that, whenever the
    /// pane's width changes (a tab split in two, a window resized), they
    /// scale with it, keeping their proportions and any widths the user set
    /// relative to one another. No column goes below its minimum.
    pub(in crate::app) fn fit_to(&mut self, available: f32) {
        // A pane with no width yet (its first layout frame, or a tile dragged
        // shut) has nothing to fit. Recording it would leave every later width
        // with no previous one to scale from, and the columns stuck at their
        // minimums.
        if available <= 0.0 {
            return;
        }
        let scale = match self.fitted_to {
            None => available / self.width(),
            Some(previous) if (available - previous).abs() >= 0.5 && previous > 0.0 => available / previous,
            Some(_) => return,
        };
        for (column, width) in &mut self.columns {
            *width = (*width * scale).max(column.minimum());
        }
        self.fitted_to = Some(available);
        self.initialized = true;
    }
    pub(in crate::app) fn width(&self) -> f32 {
        self.columns.iter().map(|(_, width)| width).sum()
    }
    fn toggle_sort(&mut self, column: FolderColumn) {
        self.sort = Some((
            column,
            self.sort
                .is_some_and(|(active, descending)| active == column && !descending),
        ));
    }
    fn reorder(&mut self, source: FolderColumn, target: FolderColumn) {
        if source == FolderColumn::Name || target == FolderColumn::Name || source == target {
            return;
        }
        let from = self
            .columns
            .iter()
            .position(|(column, _)| *column == source)
            .unwrap();
        let to = self
            .columns
            .iter()
            .position(|(column, _)| *column == target)
            .unwrap();
        let column = self.columns.remove(from);
        self.columns.insert(to, column);
    }
    fn resize(&mut self, index: usize, delta: f32) {
        let (column, width) = &mut self.columns[index];
        *width = (*width + delta).max(column.minimum());
    }
}

#[derive(Clone, Default, PartialEq)]
struct FileDetails {
    modified: Option<SystemTime>,
    size: Option<u64>,
    date: String,
}
impl FileDetails {
    /// What the file system says of `path` now.
    fn read(path: &Path) -> Self {
        let metadata = std::fs::metadata(path).ok();
        let modified = metadata
            .as_ref()
            .and_then(|metadata| metadata.modified().ok());
        Self {
            modified,
            size: metadata
                .filter(|metadata| metadata.is_file())
                .map(|metadata| metadata.len()),
            date: modified.and_then(local_date).unwrap_or_else(|| "—".into()),
        }
    }
}
/// How many paths the date cache holds before it drops stale ones.
const DATE_CACHE_PRUNE_AT: usize = 4096;
/// How long a path not drawn since stays in the date cache once it prunes.
const DATE_CACHE_KEEP: Duration = Duration::from_secs(30);
/// How long a path's details are shown before they are read again.
const DATE_CACHE_FRESH: Duration = Duration::from_secs(2);

/// The dates and sizes the folder table shows, read off the UI thread: a row
/// asks, and is answered with what is known (nothing the first time, the last
/// reading once it is older than [`DATE_CACHE_FRESH`]) while one worker reads
/// the paths asked for and repaints.
#[derive(Clone, Default)]
pub(in crate::app) struct FolderDateCache(Arc<Mutex<DateCacheState>>);
#[derive(Default)]
struct DateCacheState {
    details: HashMap<PathBuf, (Instant, FileDetails)>,
    /// Paths asked for and not read yet.
    queued: std::collections::HashSet<PathBuf>,
    /// Whether a worker is reading `queued`.
    reading: bool,
    /// Bumped whenever a reading changes what a path shows, so a sort by
    /// date or size orders again.
    revision: u64,
}
impl FolderDateCache {
    /// `path`'s details as last read, `None` before the first reading; asks
    /// for a reading when there is none or it is stale.
    fn details(&self, path: &Path, ctx: &egui::Context) -> Option<FileDetails> {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let known = state.details.get(path);
        if let Some((at, details)) = known
            && at.elapsed() < DATE_CACHE_FRESH
        {
            return Some(details.clone());
        }
        let known = known.map(|(_, details)| details.clone());
        if !state.queued.contains(path) {
            state.queued.insert(path.to_owned());
        }
        let spawn = !state.reading;
        state.reading = true;
        drop(state);
        if spawn {
            self.spawn_reader(ctx.clone());
        }
        known
    }

    /// A worker that reads every queued path, then repaints, until none are left.
    fn spawn_reader(&self, ctx: egui::Context) {
        let cache = self.clone();
        let spawned = std::thread::Builder::new()
            .name("folder table dates".to_owned())
            .spawn(move || {
                loop {
                    let paths: Vec<PathBuf> = {
                        let mut state = cache.0.lock().unwrap_or_else(|error| error.into_inner());
                        if state.queued.is_empty() {
                            state.reading = false;
                            return;
                        }
                        state.queued.iter().cloned().collect()
                    };
                    let read: Vec<(PathBuf, FileDetails)> =
                        paths.into_iter().map(|path| {
                            let details = FileDetails::read(&path);
                            (path, details)
                        }).collect();
                    let mut state = cache.0.lock().unwrap_or_else(|error| error.into_inner());
                    // Rows scrolled past are not drawn again soon, so once the
                    // map is large what has not been refreshed lately goes,
                    // rather than every path ever shown staying for the session.
                    if state.details.len() >= DATE_CACHE_PRUNE_AT {
                        state.details.retain(|_, (at, _)| at.elapsed() < DATE_CACHE_KEEP);
                    }
                    let mut changed = false;
                    for (path, details) in read {
                        state.queued.remove(&path);
                        changed |= state.details.get(&path).is_none_or(|(_, old)| *old != details);
                        state.details.insert(path, (Instant::now(), details));
                    }
                    if changed {
                        state.revision += 1;
                        drop(state);
                        ctx.request_repaint();
                    }
                }
            });
        // No thread to read them: leave the paths unread rather than block
        // the frame, and let a later ask try again.
        if spawned.is_err() {
            self.0.lock().unwrap_or_else(|error| error.into_inner()).reading = false;
        }
    }

    fn revision(&self) -> u64 {
        self.0.lock().unwrap_or_else(|error| error.into_inner()).revision
    }
}

#[derive(Clone)]
struct FolderTable {
    columns: Vec<(FolderColumn, egui::Rect)>,
    sort: Option<(FolderColumn, bool)>,
    root: Option<PathBuf>,
    keywords: Arc<BTreeMap<String, Vec<String>>>,
    /// Each keyword's spelling, colour and order.
    catalog: Arc<crate::core::keyword_catalog::KeywordCatalog>,
    dates: FolderDateCache,
}
fn table_id() -> egui::Id {
    egui::Id::unique("folder_browser_table_columns")
}

/// The column sort on, if any, with the date readings' revision when it
/// sorts by date or size: a listing sorted by those orders again as the
/// readings land.
pub(in crate::app) fn folder_table_sort_signature(ui:&Ui)->Option<(FolderColumn,bool,u64)> {
    let table = ui.data(|data|data.get_temp::<Arc<FolderTable>>(table_id()))?;
    let (column, descending) = table.sort?;
    Some((column, descending, table.dates_revision(column)))
}

pub(in crate::app) fn begin_folder_table(
    ui: &mut Ui,
    root: Option<PathBuf>,
    keywords: Arc<BTreeMap<String, Vec<String>>>,
    catalog: Arc<crate::core::keyword_catalog::KeywordCatalog>,
    dates: FolderDateCache,
    layout: &mut FolderTableLayout,
) {
    if !layout.initialized {
        // Fit the pane when it first opens: wider stretches every column,
        // narrower shrinks them, but never below a column's minimum.
        let scale = ui.available_width() / layout.width();
        for (column, width) in &mut layout.columns {
            *width = (*width * scale).max(column.minimum());
        }
        layout.initialized = true;
    }
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(
            ui.available_width().max(layout.width()),
            TABLE_HEADER_HEIGHT,
        ),
        Sense::hover(),
    );
    ui.painter().add(table_header_background(rect));
    let mut x = rect.left();
    let mut columns = Vec::new();
    let mut reorder = None;
    let mut clicked = None;
    // Sizes and order may change while interacting; the next repaint applies them together.
    for (index, (column, width)) in layout.columns.clone().into_iter().enumerate() {
        let cell = egui::Rect::from_min_max(
            egui::pos2(x, rect.top()),
            egui::pos2(x + width, rect.bottom()),
        );
        columns.push((column, cell));
        let header = ui.interact(
            cell.shrink2(Vec2::new(5.0, 0.0)),
            ui.make_persistent_id(("folder_column", column)),
            if column == FolderColumn::Name {
                Sense::click()
            } else {
                Sense::click_and_drag()
            },
        );
        if header.clicked() {
            clicked = Some(column);
        }
        if header.drag_started() {
            header.dnd_set_drag_payload(column);
        }
        if column != FolderColumn::Name {
            if header.dnd_hover_payload::<FolderColumn>().is_some() {
                ui.painter().rect_stroke(
                    cell.shrink(2.0),
                    0.0,
                    Stroke::new(1.0_f32, ui.visuals().selection.stroke.color),
                egui::StrokeKind::Middle,
                );
            }
            if let Some(source) = header.dnd_release_payload::<FolderColumn>() {
                reorder = Some((*source, column));
            }
        }
        let arrow = match layout.sort {
            Some((active, descending)) if active == column => {
                if descending {
                    " ▼"
                } else {
                    " ▲"
                }
            }
            _ => "",
        };
        let label = format!("{}{arrow}", column.label());
        let text_offset = if column == FolderColumn::Name {
            ui.spacing().indent + ui.spacing().item_spacing.x + 21.0
        } else {
            8.0
        };
        ui.painter()
            .with_clip_rect(ui.clip_rect().intersect(cell.shrink2(Vec2::new(8.0, 0.0))))
            .text(
                cell.left_center() + Vec2::new(text_offset, 0.0),
                Align2::LEFT_CENTER,
                label,
                table_header_font(ui),
                ui.visuals().strong_text_color(),
            );
        let resize = table_header_resize_divider(ui, rect, cell.right(),
            ui.make_persistent_id(("folder_column_resize", column)));
        // Ignore travel to the handle on the press frame.
        if resize.dragged() && !ui.input(|input| input.pointer.any_pressed()) {
            layout.resize(index, ui.input(|input| input.pointer.delta().x));
            ui.ctx().request_repaint();
        }
        x += width;
    }
    paint_table_header_rule(ui, rect);
    if let Some(column) = clicked {
        layout.toggle_sort(column);
    }
    if let Some((source, target)) = reorder {
        layout.reorder(source, target);
        ui.ctx().request_repaint();
    }
    ui.data_mut(|data| {
        // Shared, not cloned: every row of every frame reads it, and a copy
        // held the columns, the root path and three shared maps.
        data.insert_temp(
            table_id(),
            Arc::new(FolderTable {
                columns,
                sort: layout.sort,
                root,
                keywords,
                catalog,
                dates,
            }),
        )
    });
}
pub(in crate::app) fn end_folder_table(ui: &Ui) {
    ui.data_mut(|data| data.remove::<Arc<FolderTable>>(table_id()));
}
pub(in crate::app) fn folder_name_clip(ui: &Ui) -> egui::Rect {
    let mut clip = ui.clip_rect();
    if let Some(table) = ui.data(|data| data.get_temp::<Arc<FolderTable>>(table_id())) {
        clip.max.x = clip.max.x.min(table.columns[0].1.right() - 8.0);
    }
    clip
}
pub(in crate::app) fn folder_table_active(ui: &Ui) -> bool {
    ui.data(|data| data.get_temp::<Arc<FolderTable>>(table_id()).is_some())
}
pub(in crate::app) fn paint_folder_columns(
    ui: &Ui,
    rect: egui::Rect,
    entry: Option<&TagEntry>,
    folder: Option<&Path>,
) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let Some(table) = ui.data(|data| data.get_temp::<Arc<FolderTable>>(table_id())) else {
        return;
    };
    let path = entry
        .and_then(entry_loose_file)
        .or_else(|| folder.and_then(|folder| table.root.as_ref().map(|root| root.join(folder))));
    let details = path.as_deref().map(|path| table.dates.details(path, ui.ctx()));
    for (column, header) in table.columns.iter().skip(1) {
        let cell = egui::Rect::from_min_max(
            egui::pos2(header.left() + 8.0, rect.top()),
            egui::pos2(header.right() - 8.0, rect.bottom()),
        );
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(cell));
        if *column == FolderColumn::Keywords {
            // A tag's keywords, or a folder's own.
            let key = entry
                .map(|entry| entry.key.clone())
                .or_else(|| folder.and_then(|folder| table.folder_key(folder)));
            let Some(key) = key else {
                continue;
            };
            let keywords = crate::core::keywords::keywords_in(&table.keywords, &key);
            if keywords.is_empty() {
                continue;
            }
            let catalog = &table.catalog;
            let keywords = catalog.ordered(keywords);
            let font = FontId::proportional(12.0);
            let mut x = cell.left();
            for keyword in &keywords {
                let label = catalog.display(keyword);
                let colour = catalog.colour(keyword);
                let width = crate::app::ui_kit::keyword_pill_width(&painter, label, &font, 0.0);
                let pill = egui::Rect::from_min_size(
                    egui::pos2(x, rect.center().y - 9.0),
                    Vec2::new(width, 18.0),
                );
                crate::app::ui_kit::paint_keyword_pill(&painter, pill, label, &font, colour);
                x = pill.right() + 4.0;
            }
            let names: Vec<&str> = keywords.iter().map(|keyword| catalog.display(keyword)).collect();
            ui.interact(
                cell,
                ui.make_persistent_id(("folder_keywords", &key)),
                Sense::hover(),
            )
            .on_hover_text(names.join(", "));
        } else {
            let text = match (column, &details) {
                // Not read yet: blank until the reading lands.
                (_, Some(None)) => String::new(),
                (FolderColumn::Modified, Some(Some(details))) => details.date.clone(),
                (FolderColumn::Modified, None) => "—".into(),
                (FolderColumn::Size, _) if folder.is_some() => String::new(),
                (FolderColumn::Size, Some(Some(details))) => {
                    details.size.map(format_file_size).unwrap_or_else(|| "—".into())
                }
                (FolderColumn::Size, None) => "—".into(),
                _ => unreachable!(),
            };
            painter.text(
                cell.left_center(),
                Align2::LEFT_CENTER,
                text,
                FontId::proportional(12.5),
                text_dark(),
            );
        }
    }
}
pub(in crate::app) fn format_file_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB"] {
        // Promote by the value as it will print: 1023.96 KB rounds to
        // "1024.0 KB", which reads better as the next unit up.
        if value < 1023.95 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    format!("{value:.1} {unit}")
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum SortValue {
    Name(String),
    Date(SystemTime),
    Size(u64),
    Keywords(Vec<String>),
}
impl FolderTable {
    /// The date readings' revision for a sort by `column`: 0 for a column
    /// that does not read them.
    fn dates_revision(&self, column: FolderColumn) -> u64 {
        match column {
            FolderColumn::Modified | FolderColumn::Size => self.dates.revision(),
            FolderColumn::Name | FolderColumn::Keywords => 0,
        }
    }

    /// A folder's keyword key, for a folder `relative` to the root.
    fn folder_key(&self, relative: &Path) -> Option<String> {
        self.root.as_ref().map(|root| {
            crate::core::tag_key::folder_entry_key(root, &tag_path::relative_tag_path(relative))
        })
    }

    fn value(
        &self,
        ctx: &egui::Context,
        column: FolderColumn,
        name: &str,
        path: Option<&Path>,
        key: Option<&str>,
    ) -> Option<SortValue> {
        match column {
            FolderColumn::Name => Some(SortValue::Name(name.to_ascii_lowercase())),
            FolderColumn::Modified => path
                .and_then(|path| self.dates.details(path, ctx)?.modified)
                .map(SortValue::Date),
            FolderColumn::Size => path
                .and_then(|path| self.dates.details(path, ctx)?.size)
                .map(SortValue::Size),
            FolderColumn::Keywords => key
                .map(|key| crate::core::keywords::keywords_in(&self.keywords, key))
                .filter(|list| !list.is_empty())
                // In the order the cell shows them, the user's catalog order,
                // so a sorted column reads as sorted.
                .map(|list| SortValue::Keywords(self.catalog.ordered(list))),
        }
    }
}
fn compare_values(a: &Option<SortValue>, b: &Option<SortValue>, descending: bool) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => {
            if descending {
                b.cmp(a)
            } else {
                a.cmp(b)
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}
/// What a column sort orders by besides the rows themselves: the column,
/// its direction, the keyword maps a Keywords sort reads, and the date
/// readings a date or size sort reads. `None` when no column sort is on.
pub(in crate::app) fn table_sort_signature(ui: &Ui) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let table = ui.data(|data| data.get_temp::<Arc<FolderTable>>(table_id()))?;
    let sort = table.sort?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (
        sort,
        Arc::as_ptr(&table.keywords) as usize,
        Arc::as_ptr(&table.catalog) as usize,
        table.dates_revision(sort.0),
    )
        .hash(&mut hasher);
    Some(hasher.finish())
}

pub(in crate::app) fn table_order_entries(
    ui: &Ui,
    indices: &[usize],
    entries: &[TagEntry],
) -> Option<Vec<usize>> {
    let table = ui.data(|data| data.get_temp::<Arc<FolderTable>>(table_id()))?;
    let (column, descending) = table.sort?;
    let mut rows: Vec<_> = indices
        .iter()
        .map(|&index| {
            let entry = &entries[index];
            let name = tag_path::name(&entry.display_path).to_ascii_lowercase();
            let path = entry_loose_file(entry);
            (
                index,
                table.value(ui.ctx(), column, &name, path.as_deref(), Some(&entry.key)),
                name,
            )
        })
        .collect();
    rows.sort_by(|a, b| {
        compare_values(&a.1, &b.1, descending)
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.0.cmp(&b.0))
    });
    Some(rows.into_iter().map(|row| row.0).collect())
}
pub(in crate::app) fn table_order_folders(ui: &Ui, nodes: &[TagTreeNode]) -> Option<Vec<usize>> {
    let table = ui.data(|data| data.get_temp::<Arc<FolderTable>>(table_id()))?;
    let (column, descending) = table.sort?;
    let mut rows: Vec<_> = nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let name = node.label.to_ascii_lowercase();
            let path = table.root.as_ref().map(|root| root.join(&node.rel_path));
            let key = table.folder_key(&node.rel_path);
            (
                index,
                table.value(ui.ctx(), column, &name, path.as_deref(), key.as_deref()),
                name,
            )
        })
        .collect();
    rows.sort_by(|a, b| {
        compare_values(&a.1, &b.1, descending)
            .then_with(|| {
                if column == FolderColumn::Name && descending {
                    b.2.cmp(&a.2)
                } else {
                    a.2.cmp(&b.2)
                }
            })
            .then_with(|| a.0.cmp(&b.0))
    });
    Some(rows.into_iter().map(|row| row.0).collect())
}

pub(in crate::app) fn local_date(time: SystemTime) -> Option<String> {
    let seconds: libc::time_t = time
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs()
        .try_into()
        .ok()?;
    let mut calendar = std::mem::MaybeUninit::<libc::tm>::uninit();
    // Both APIs write into caller-owned storage, avoiding localtime's shared static buffer.
    #[cfg(windows)]
    // SAFETY: both pointers refer to live locals for the whole call, and
    // `localtime_s` only writes through the first.
    let success = unsafe { libc::localtime_s(calendar.as_mut_ptr(), &seconds) == 0 };
    #[cfg(not(windows))]
    // SAFETY: both pointers refer to live locals for the whole call, and
    // `localtime_r` only writes through the second.
    let success = unsafe { !libc::localtime_r(&seconds, calendar.as_mut_ptr()).is_null() };
    if !success {
        return None;
    }
    // SAFETY: the call above succeeded, so it filled in every field of `calendar`.
    let calendar = unsafe { calendar.assume_init() };
    Some(format!(
        "{:04}-{:02}-{:02}  {:02}:{:02}",
        calendar.tm_year + 1900,
        calendar.tm_mon + 1,
        calendar.tm_mday,
        calendar.tm_hour,
        calendar.tm_min
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opened full width, then split in two: the columns follow the pane
    /// down to fit, and back up when it widens again, never below their
    /// minimums.
    #[test]
    fn the_columns_follow_the_panes_width() {
        let mut layout = FolderTableLayout::default();
        layout.fit_to(1200.0);
        assert!((layout.width() - 1200.0).abs() < 0.5, "fills the pane: {}", layout.width());
        layout.fit_to(600.0);
        assert!((layout.width() - 600.0).abs() < 0.5, "fits the half: {}", layout.width());
        layout.fit_to(1200.0);
        assert!((layout.width() - 1200.0).abs() < 0.5, "and back: {}", layout.width());
        layout.fit_to(200.0);
        for (column, width) in &layout.columns {
            assert!(*width >= column.minimum(), "{column:?} at {width}");
        }
    }

    /// The Keywords column sorts by the keywords as its cells show them, in
    /// the catalog's order rather than the stored alphabetical one.
    #[test]
    fn keywords_sort_in_the_order_their_cells_show() {
        let mut catalog = crate::core::keyword_catalog::KeywordCatalog::default();
        catalog.ensure("wip");
        catalog.ensure("alpha");
        let table = FolderTable {
            columns: Vec::new(),
            sort: None,
            root: None,
            keywords: Arc::new(BTreeMap::from([(
                "objects\\crate.biped".to_owned(),
                vec!["alpha".to_owned(), "wip".to_owned()],
            )])),
            catalog: Arc::new(catalog),
            dates: FolderDateCache::default(),
        };
        let value = table.value(&egui::Context::default(), FolderColumn::Keywords, "crate", None, Some("objects\\crate.biped"));
        assert!(
            value == Some(SortValue::Keywords(vec!["wip".to_owned(), "alpha".to_owned()])),
            "sorted by the catalog's order"
        );
    }

    /// A pane seen at no width is skipped, so the columns still fill it once
    /// it has one.
    #[test]
    fn a_pane_seen_at_no_width_still_fits_once_it_has_one() {
        let mut layout = FolderTableLayout::default();
        layout.fit_to(0.0);
        layout.fit_to(1200.0);
        assert!((layout.width() - 1200.0).abs() < 0.5, "fills the pane: {}", layout.width());
        layout.fit_to(0.0);
        layout.fit_to(600.0);
        assert!((layout.width() - 600.0).abs() < 0.5, "follows it: {}", layout.width());
    }

    #[test]
    fn header_click_resize_and_drag_reorder_work_and_name_stays_first() {
        let ctx = egui::Context::default();
        let mut layout = FolderTableLayout::default();
        let frame = |layout: &mut FolderTableLayout, events: Vec<egui::Event>| {
            let mut columns = Vec::new();
            let _ = crate::app::run_ui_test(&ctx, 
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1100.0, 400.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        begin_folder_table(
                            ui,
                            None,
                            Arc::new(BTreeMap::new()),
                            Arc::default(),
                            FolderDateCache::default(),
                            layout,
                        );
                        columns = ui
                            .data(|data| data.get_temp::<Arc<FolderTable>>(table_id()).unwrap().columns.clone());
                        end_folder_table(ui);
                    });
                },
            );
            columns
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let columns = frame(&mut layout, vec![]);
        let date_center = columns[1].1.center();
        for descending in [false, true, false] {
            frame(
                &mut layout,
                vec![
                    egui::Event::PointerMoved(date_center),
                    button(date_center, true),
                ],
            );
            frame(&mut layout, vec![button(date_center, false)]);
            assert_eq!(layout.sort, Some((FolderColumn::Modified, descending)));
        }
        let divider = columns[0].1.right_center();
        let before = layout.columns[0].1;
        frame(
            &mut layout,
            vec![egui::Event::PointerMoved(divider), button(divider, true)],
        );
        let moved = divider + Vec2::new(40.0, 0.0);
        frame(&mut layout, vec![egui::Event::PointerMoved(moved)]);
        frame(&mut layout, vec![button(moved, false)]);
        assert!(
            (layout.columns[0].1 - before - 40.0).abs() < 0.1,
            "before={before}, after={}",
            layout.columns[0].1
        );
        let columns = frame(&mut layout, vec![]);
        let source = columns[3].1.center();
        let target = columns[1].1.center();
        frame(
            &mut layout,
            vec![egui::Event::PointerMoved(source), button(source, true)],
        );
        frame(
            &mut layout,
            vec![egui::Event::PointerMoved(source + Vec2::new(-20.0, 0.0))],
        );
        frame(&mut layout, vec![egui::Event::PointerMoved(target)]);
        frame(&mut layout, vec![button(target, false)]);
        assert_eq!(layout.columns[1].0, FolderColumn::Keywords);
        layout.reorder(FolderColumn::Name, FolderColumn::Size);
        layout.reorder(FolderColumn::Size, FolderColumn::Name);
        assert_eq!(layout.columns[0].0, FolderColumn::Name);
        layout.resize(0, -10_000.0);
        assert_eq!(layout.columns[0].1, FolderColumn::Name.minimum());
    }

    #[test]
    fn sibling_sort_uses_numeric_sizes_dates_and_keywords_with_unknowns_last() {
        let ctx = egui::Context::default();
        let entries: Vec<_> = ["z", "a", "missing"]
            .into_iter()
            .map(|name| TagEntry {
                key: name.into(),
                display_path: format!("{name}.bitmap"),
                group_tag: u32::from_be_bytes(*b"bitm"),
                group_name: None,
                location: TagEntryLocation::LooseFile(PathBuf::from(name)),
            })
            .collect();
        let cache = FolderDateCache::default();
        for (name, size, seconds) in [("z", 9, 10), ("a", 100, 20)] {
            cache.0.lock().unwrap().details.insert(
                name.into(),
                (
                    Instant::now(),
                    FileDetails {
                        modified: Some(UNIX_EPOCH + Duration::from_secs(seconds)),
                        size: Some(size),
                        date: String::new(),
                    },
                ),
            );
        }
        let keywords = Arc::new(BTreeMap::from([
            ("z".into(), vec!["alpha".into()]),
            ("a".into(), vec!["wip".into()]),
        ]));
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let mut layout = FolderTableLayout::default();
                for column in [
                    FolderColumn::Size,
                    FolderColumn::Modified,
                    FolderColumn::Keywords,
                ] {
                    layout.sort = Some((column, false));
                    begin_folder_table(ui, None, Arc::clone(&keywords), Arc::default(), cache.clone(), &mut layout);
                    assert_eq!(
                        table_order_entries(ui, &[0, 1, 2], &entries),
                        Some(vec![0, 1, 2])
                    );
                    end_folder_table(ui);
                    layout.toggle_sort(column);
                    begin_folder_table(ui, None, Arc::clone(&keywords), Arc::default(), cache.clone(), &mut layout);
                    assert_eq!(
                        table_order_entries(ui, &[0, 1, 2], &entries),
                        Some(vec![1, 0, 2])
                    );
                    end_folder_table(ui);
                }
                // Sorting receives one sibling list: entries in other branches remain untouched.
                layout.sort = Some((FolderColumn::Name, true));
                begin_folder_table(ui, None, Arc::clone(&keywords), Arc::default(), cache.clone(), &mut layout);
                assert_eq!(table_order_entries(ui, &[0, 1], &entries), Some(vec![0, 1]));
                end_folder_table(ui);
                assert_eq!(table_order_entries(ui, &[0, 1], &entries), None);
            });
        });
        assert_eq!(format_file_size(0), "0 B");
        assert_eq!(format_file_size(1024), "1.0 KB");
        assert_eq!(format_file_size(1_048_576), "1.0 MB");
        assert_eq!(format_file_size(1_073_741_824), "1.0 GB");
        assert_eq!(format_file_size(1_099_511_627_776), "1.0 TB");
    }

    /// A size just under a unit boundary rounds into the next unit rather
    /// than printing as 1024.0 of the smaller one.
    #[test]
    fn a_size_just_under_a_boundary_never_prints_as_1024_of_the_smaller_unit() {
        assert_eq!(format_file_size(1_048_575), "1.0 MB");
        assert_eq!(format_file_size(1_073_741_823), "1.0 GB");
        assert_eq!(format_file_size(1_048_524), "1023.9 KB");
    }

    #[test]
    fn table_columns_align_across_tree_depths_and_do_not_leak_into_sidebar() {
        let ctx = egui::Context::default();
        let entry = TagEntry {
            key: "example".into(),
            display_path: "objects\\example.bitmap".into(),
            group_tag: u32::from_be_bytes(*b"bitm"),
            group_name: None,
            location: TagEntryLocation::Monolithic {
                name: "example".into(),
                group_tag: u32::from_be_bytes(*b"bitm"),
            },
        };
        let mut keyword_map = BTreeMap::new();
        keyword_map.insert(entry.key.clone(), vec!["wip".into(), "needs work".into()]);
        let output = crate::app::run_ui_test(&ctx, 
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(900.0, 500.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let sidebar_clip = ui.clip_rect();
                    assert_eq!(folder_name_clip(ui), sidebar_clip);
                    begin_folder_table(
                        ui,
                        None,
                        Arc::new(keyword_map.clone()),
                        Arc::default(),
                        FolderDateCache::default(),
                        &mut FolderTableLayout::default(),
                    );
                    assert!(folder_name_clip(ui).right() < sidebar_clip.right());
                    draw_entry_row(ui, &entry, EntryRow { double_click_to_open: true, reserve_disclosure: true, ..EntryRow::default() });
                    ui.indent("nested", |ui| {
                        draw_entry_row(ui, &entry, EntryRow { double_click_to_open: true, reserve_disclosure: true, ..EntryRow::default() });
                    });
                    end_folder_table(ui);
                    assert_eq!(folder_name_clip(ui), sidebar_clip);
                    draw_entry_row(ui, &entry, EntryRow { double_click_to_open: true, reserve_disclosure: true, ..EntryRow::default() });
                });
            },
        );
        let text_positions = |text: &str| -> Vec<f32> {
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(shape) if shape.galley.job.text == text => Some(shape.pos.x),
                    _ => None,
                })
                .collect()
        };
        for heading in ["Name", "Date Modified", "Size", "Keywords"] {
            assert_eq!(text_positions(heading).len(), 1);
        }
        assert_eq!(
            text_positions("Name")[0],
            text_positions("example.bitmap")[0]
        );
        for text in ["wip", "needs work"] {
            let positions = text_positions(text);
            assert_eq!(
                positions.len(),
                2,
                "Only the two folder table rows display {text}"
            );
            assert_eq!(positions[0], positions[1], "Nested rows must align {text}");
        }
    }

    /// Asks for `path`'s date until the worker has read it.
    fn read_date(cache: &FolderDateCache, ctx: &egui::Context, path: &Path) -> String {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(details) = cache.details(path, ctx) {
                return details.date;
            }
            assert!(Instant::now() < deadline, "the date of {} was never read", path.display());
            std::thread::yield_now();
        }
    }

    #[test]
    fn dates_use_filesystem_metadata_and_missing_files_have_no_date() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let expected = local_date(std::fs::metadata(&path).unwrap().modified().unwrap()).unwrap();
        let cache = FolderDateCache::default();
        let ctx = egui::Context::default();
        assert_eq!(read_date(&cache, &ctx, &path), expected);
        assert_eq!(read_date(&cache, &ctx, &path.with_extension("definitely-missing")), "—");
    }

    /// A row's first ask is answered from no reading at all, not by a read
    /// on the frame's thread; the reading lands later and moves the
    /// revision a date sort is keyed on.
    #[test]
    fn a_first_ask_reads_nothing_on_the_frame_and_the_reading_moves_the_revision() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let cache = FolderDateCache::default();
        let ctx = egui::Context::default();
        let before = cache.revision();
        assert!(cache.details(&path, &ctx).is_none(), "nothing known before the worker reads it");
        assert!(!read_date(&cache, &ctx, &path).is_empty());
        assert!(cache.revision() > before, "the reading moved the revision");
        // Read again while fresh: answered from the cache, the revision stays.
        let after = cache.revision();
        assert!(cache.details(&path, &ctx).is_some());
        assert_eq!(cache.revision(), after);
    }
}
