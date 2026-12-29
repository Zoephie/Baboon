//! Preview names first, then apply the reviewed batch through the shared refactor job.
use super::*;
use crate::app::shell::{FolderRefactorUiState, WorkerMessage};
use crate::app::tag_ops::{duplicate::validate_leaf, folder_merge_ops};
use crate::app::ui_kit::review_rows::*;
use crate::core::group_folders::{GROUP_FOLDER_MESSAGE, TagNaming};

#[derive(Clone)]
pub(super) struct RenameItem {
    pub path: PathBuf,
    pub stem: String,
    pub extension: Option<std::ffi::OsString>,
    /// The tag's group, for its icon. `None` for folders.
    pub group_tag: Option<u32>,
    /// How the tag's game names its file, which decides what a name may be.
    pub naming: TagNaming,
}
impl RenameItem {
    /// A folder, rather than a tag of the 1999 tools, which has no extension
    /// either.
    fn is_folder(&self) -> bool {
        self.extension.is_none() && self.naming == TagNaming::Extension
    }
}
#[derive(Clone, PartialEq, Eq)]
/// One Find and Replace covers every rename: `{name}` stands for the current
/// name in both fields, so finding `{name}` replaces whole names (a prefix or
/// suffix is `test_{name}`), and finding literal text replaces just that text.
pub(super) struct RenameOptions {
    pub find: String,
    pub replacement: String,
}
impl Default for RenameOptions {
    fn default() -> Self {
        Self {
            find: "{name}".into(),
            replacement: "{name}".into(),
        }
    }
}
struct PreviewRow {
    target: PathBuf,
    error: Option<String>,
    changed: bool,
}
use crate::core::tag_key::path_identity as path_key;

/// Substitutions never parse the inserted name again: a literal token in an
/// existing filename must remain a literal part of that filename.
pub(in crate::app) fn template(pattern: &str, name: &str) -> Result<String, String> {
    let mut rest = pattern;
    let mut output = String::new();
    while !rest.is_empty() {
        if let Some(tail) = rest.strip_prefix("{{") {
            output.push('{');
            rest = tail;
        } else if let Some(tail) = rest.strip_prefix("}}") {
            output.push('}');
            rest = tail;
        } else if let Some(tail) = rest.strip_prefix("{name}") {
            output.push_str(name);
            rest = tail;
        } else if rest.starts_with('{') {
            return Err("Use {name}; double braces for literal braces".into());
        } else {
            let character = rest.chars().next().unwrap();
            output.push(character);
            rest = &rest[character.len_utf8()..];
        }
    }
    Ok(output)
}
fn occupied_names(items: &[RenameItem]) -> Result<HashSet<String>, String> {
    let parents: HashSet<_> = items.iter().filter_map(|item| item.path.parent()).collect();
    let mut occupied = HashSet::new();
    for parent in parents {
        for entry in fs::read_dir(parent).map_err(|e| e.to_string())? {
            occupied.insert(path_key(&entry.map_err(|e| e.to_string())?.path()));
        }
    }
    Ok(occupied)
}
/// Tag paths are case-insensitive to Windows and the engines, so Find ignores
/// letter case: `Bugger` finds `bugger`.
fn replace_literal(input: &str, find: &str, replacement: &str) -> String {
    if find.is_empty() {
        return input.to_owned();
    }
    let count = find.chars().count();
    let folded = find.to_lowercase();
    let mut rest = input;
    let mut result = String::new();
    while !rest.is_empty() {
        let end = rest
            .char_indices()
            .nth(count)
            .map(|(index, _)| index)
            .unwrap_or(rest.len());
        if rest[..end].chars().count() == count && rest[..end].to_lowercase() == folded {
            result.push_str(replacement);
            rest = &rest[end..];
        } else {
            let character = rest.chars().next().unwrap();
            result.push(character);
            rest = &rest[character.len_utf8()..];
        }
    }
    result
}
fn preview(
    items: &[RenameItem],
    options: &RenameOptions,
    occupied: &HashSet<String>,
) -> Vec<PreviewRow> {
    let mut rows = Vec::new();
    for item in items {
        let result = (|| {
            let find = template(&options.find, &item.stem)?;
            let replacement = template(&options.replacement, &item.stem)?;
            // Nothing to find leaves every name as it is.
            let name = replace_literal(&item.stem, &find, &replacement);
            // Unmatched rows stay untouched, including unusual names that the
            // application's naming rules would reject for a newly named tag.
            if name == item.stem {
                return Ok(item.path.clone());
            }
            let name = validate_leaf(&name, item.naming, "Names", "Enter a name")?;
            let mut leaf = std::ffi::OsString::from(name);
            if let Some(extension) = &item.extension {
                leaf.push(".");
                leaf.push(extension);
            }
            let target = item.path.with_file_name(leaf);
            if path_key(&target) == path_key(&item.path) {
                return Err("Only the letter case changed; choose a different name".into());
            }
            if occupied.contains(&path_key(&target)) {
                return Err("That name already exists in this folder".into());
            }
            Ok(target)
        })();
        rows.push(match result {
            Ok(target) => PreviewRow {
                changed: target != item.path,
                target,
                error: None,
            },
            Err(error) => PreviewRow {
                target: item.path.clone(),
                changed: false,
                error: Some(error),
            },
        });
    }
    let mut targets = HashMap::<String, Vec<usize>>::new();
    for (index, row) in rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.error.is_none())
    {
        targets
            .entry(path_key(&row.target))
            .or_default()
            .push(index);
    }
    for group in targets.values().filter(|group| group.len() > 1) {
        for &index in group {
            rows[index].error = Some("Several selected items would have this name".into());
        }
    }
    rows
}

/// [`path_key`] of `path`, spelled into `key` in place of a new string.
fn path_key_into(path: &Path, key: &mut String) {
    key.clear();
    key.push_str(&path.to_string_lossy());
    key.make_ascii_lowercase();
    if key.contains('/') {
        // Both separators are one byte, so the swap keeps the text UTF-8.
        let mut bytes = std::mem::take(key).into_bytes();
        for byte in &mut bytes {
            if *byte == b'/' {
                *byte = b'\\';
            }
        }
        *key = String::from_utf8(bytes).expect("one ASCII byte swapped for another");
    }
}

/// The longest leading text all of `keys` share (empty for none).
fn common_prefix<'a>(mut keys: impl Iterator<Item = &'a str>) -> &'a str {
    let Some(first) = keys.next() else {
        return "";
    };
    keys.fold(first, |common, key| {
        let mut end = common.bytes().zip(key.bytes()).take_while(|(a, b)| a == b).count();
        while !common.is_char_boundary(end) {
            end -= 1;
        }
        &common[..end]
    })
}

/// Whether [`path_key`] of the path spelled `text` starts with `prefix` (a
/// key), compared in place.
fn starts_with_key(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.bytes().zip(prefix.bytes()).all(|(byte, wanted)| {
            (if byte == b'/' { b'\\' } else { byte.to_ascii_lowercase() }) == wanted
        })
}

/// The lengths of the keys of `key`'s path and of each of its ancestors,
/// longest first, as `Path::ancestors` gives them: each ancestor's key is the
/// leading part of its path's key. `None` for a path spelled other than
/// plainly (not absolute, or with an empty or `.` segment or a separator at
/// the end), whose ancestors are left to `Path::ancestors`.
fn ancestor_key_ends(key: &str) -> Option<impl Iterator<Item = usize> + '_> {
    // Where the root ends: `\` (from `/`), or a drive's `c:\`.
    let root = if key.starts_with('\\') {
        1
    } else if key.as_bytes().get(1..3) == Some(b":\\") {
        3
    } else {
        return None;
    };
    let rest = &key[root..];
    let plain = !rest.is_empty() && !rest.ends_with('\\') && rest.split('\\').all(|segment| !segment.is_empty() && segment != ".");
    if !plain {
        return None;
    }
    let separators = rest.match_indices('\\').map(move |(at, _)| root + at).rev();
    Some(std::iter::once(key.len()).chain(separators).chain(std::iter::once(root)))
}

/// What a [`RenameReferences`] is built for: the kit's generation and whether
/// its reference index was being built, that index, the entry count and
/// whether the scan is complete. A list built for an older stamp is thrown
/// away when it lands.
#[derive(Clone)]
struct ReferencesStamp {
    generation: u64,
    building: bool,
    /// A tag that references something else than it did changes the index in
    /// place, with no entry coming or going. Nothing counts that, but an index
    /// something points at is changed at another address
    /// ([`std::sync::Arc::make_mut`]), and this pointer, which does not keep
    /// the index alive, keeps its address from being given out again.
    index: std::sync::Weak<TagDependencies>,
    entries: usize,
    complete_scan: bool,
}

impl PartialEq for ReferencesStamp {
    fn eq(&self, other: &Self) -> bool {
        self.generation == other.generation
            && self.building == other.building
            && self.index.ptr_eq(&other.index)
            && self.entries == other.entries
            && self.complete_scan == other.complete_scan
    }
}

impl ReferencesStamp {
    /// `None` while the kit has no reference index.
    fn of(kit: &crate::app::kits::Kit) -> Option<Self> {
        let source = kit.source.as_ref()?;
        Some(Self {
            generation: kit.generation,
            building: kit.index_jobs.building_references,
            index: std::sync::Arc::downgrade(source.reverse_dependencies.as_ref()?),
            entries: source.full_entry_set().len(),
            complete_scan: source.complete_scan,
        })
    }
}

/// What [`RenameReferences::build`] reads of the kit, taken on the UI thread
/// without copying (the entries and the index are shared), so the build can
/// run on a worker while the dialog goes on drawing.
struct ReferencesSnapshot {
    entries: std::sync::Arc<Vec<TagEntry>>,
    names: TagNameIndex,
    index: std::sync::Arc<TagDependencies>,
    complete_scan: bool,
}

impl ReferencesSnapshot {
    /// `None` while the kit has no reference index.
    fn of(source: &LoadedSourceData) -> Option<Self> {
        Some(Self {
            entries: source.shared_full_entry_set(),
            names: source.names.clone(),
            index: source.reverse_dependencies.clone()?,
            complete_scan: source.complete_scan,
        })
    }
}

/// A referrer list being built on a worker, and the stamp it is for.
struct ReferencesJob {
    stamp: ReferencesStamp,
    receiver: std::sync::mpsc::Receiver<Option<RenameReferences>>,
}

/// Known referrers for the entire selection, available before editing names.
struct RenameReferences {
    complete: bool,
    /// Display path and tag group of each known referring tag.
    paths: Vec<(String, u32)>,
    /// For each selected folder, the tags beneath it, which get new paths
    /// when it is renamed. Zero for selected tags.
    inside: Vec<usize>,
}
impl RenameReferences {
    /// The list for `items` as `source` stands, built here and now.
    #[cfg(test)]
    fn new(items: &[RenameItem], source: &LoadedSourceData) -> Option<Self> {
        Some(Self::build(items, &ReferencesSnapshot::of(source)?))
    }
    /// Start building the list for `items` from `source` on a worker; the
    /// dialog polls the job each frame ([`BulkRenameDialog::poll_references`]).
    /// It took 11-28 ms on Reach's 62,016 tags (and more on a large folder
    /// selection), all of it on the UI thread inside the dialog's draw.
    fn spawn(
        items: &[RenameItem],
        source: &LoadedSourceData,
        stamp: ReferencesStamp,
        ctx: &egui::Context,
    ) -> Option<ReferencesJob> {
        let snapshot = ReferencesSnapshot::of(source)?;
        let items = items.to_vec();
        let (sender, receiver) = std::sync::mpsc::channel();
        crate::app::shell::spawn_worker(
            &sender,
            ctx,
            move || Some(Self::build(&items, &snapshot)),
            // A build that panicked leaves the list unknown, which the dialog
            // says; the rename itself checks references again.
            |_| None,
        );
        Some(ReferencesJob { stamp, receiver })
    }
    fn build(items: &[RenameItem], snapshot: &ReferencesSnapshot) -> Self {
        let index = &*snapshot.index;
        let entries = snapshot.entries.as_slice();
        let owners: HashMap<_, _> = items
            .iter()
            .enumerate()
            .map(|(i, item)| (path_key(&item.path), i))
            .collect();
        let mut keys = vec![HashSet::new(); items.len()];
        let mut inside = vec![0; items.len()];
        // Each entry's key is spelled once, into one reused buffer, and its
        // ancestors' keys are its prefixes, down to the shortest selected
        // item's: a key allocated per ancestor per entry made this 83-110 ms
        // on Reach's 62,016 tags, on the UI thread.
        let shortest = owners.keys().map(String::len).min().unwrap_or(0);
        // Every selected item's key starts with this; an entry whose path
        // does not is under none of them, and is passed over unspelled.
        let common = common_prefix(owners.keys().map(String::as_str));
        let mut key = String::new();
        let mut ancestor_key = String::new();
        let mut selected = Vec::new();
        for entry in entries {
            let TagEntryLocation::LooseFile(path) = &entry.location else {
                continue;
            };
            if path.to_str().is_some_and(|text| !starts_with_key(text, common)) {
                continue;
            }
            selected.clear();
            path_key_into(path, &mut key);
            match ancestor_key_ends(&key) {
                Some(ends) => {
                    for end in ends.take_while(|&end| end >= shortest) {
                        if let Some(&item) = owners.get(&key[..end]) {
                            selected.push(item);
                        }
                    }
                }
                None => {
                    for parent in path.ancestors() {
                        path_key_into(parent, &mut ancestor_key);
                        if let Some(&item) = owners.get(ancestor_key.as_str()) {
                            selected.push(item);
                        }
                    }
                }
            }
            if selected.is_empty() {
                continue;
            }
            for &item in &selected {
                if items[item].is_folder() {
                    inside[item] += 1;
                }
            }
            let reference = crate::app::references::dependency_entry_reference_path(entry, &snapshot.names);
            for &item in &selected {
                keys[item].extend(index.dependents_for(entry.group_tag, &reference));
            }
        }
        // Only the referrers found need their paths, not every entry's.
        // Found in the same pass as whether the index holds every entry.
        let referrers: HashSet<&str> = keys.iter().flatten().copied().collect();
        let mut display: HashMap<&str, (&str, u32)> = HashMap::new();
        let mut complete = snapshot.complete_scan;
        if complete || !referrers.is_empty() {
            for entry in entries {
                if complete && !index.contains_tag(&entry.key) {
                    complete = false;
                    if referrers.is_empty() {
                        break;
                    }
                }
                if !referrers.is_empty() && referrers.contains(entry.key.as_str()) {
                    // The last entry with a key wins, as a map of them all had it.
                    display.insert(entry.key.as_str(), (entry.display_path.as_str(), entry.group_tag));
                }
            }
        }
        let by_item: Vec<Vec<(String, u32)>> = keys
            .into_iter()
            .map(|keys| {
                keys.into_iter()
                    .filter_map(|key| {
                        if let Some((path, group)) = display.get(key) {
                            Some(((*path).to_owned(), *group))
                        } else {
                            complete = false;
                            None
                        }
                    })
                    .collect()
            })
            .collect();
        let mut paths: Vec<_> = by_item
            .into_iter()
            .flatten()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        paths.sort_by_cached_key(|(path, _)| crate::core::source::natural_key(path));
        Self { complete, paths, inside }
    }
    /// The boxed "N References to Fix" list: each referring tag with its
    /// icon and a muted folder path, scrolling within `height`.
    /// Like the list, the note covers every selected folder: the list shows
    /// what the rename could reach, and applying renames only the items whose
    /// names change, checking their references again first.
    fn draw(
        ui: &mut Ui,
        references: Option<&Self>,
        scripts: &ScriptRows,
        refreshing: bool,
        game: Option<GameId>,
        height: f32,
    ) {
        let mut notes = Vec::new();
        let moved: usize = references.map_or(0, |references| references.inside.iter().sum());
        if moved > 0 {
            notes.push(folder_tags_note(moved, "renamed folders"));
        }
        match references {
            None => notes.push("Reference list is not ready yet. References are still checked and fixed when renaming.".to_owned()),
            Some(_) if refreshing => notes.push("Refreshing references; showing the last known list.".to_owned()),
            Some(references) if !references.complete => notes.push("This list is incomplete; it shows the references currently known.".to_owned()),
            _ => {}
        }
        let paths = references.map_or(&[][..], |references| &references.paths[..]);
        draw_references_box(
            ui,
            &references_to_fix_title(scripts.total(paths.len())),
            paths,
            scripts,
            &notes,
            game,
            height,
        );
    }
}

/// The selection footer: a button-height row with 6px above and below, like
/// the Folder and String tables' footers.
const SELECTION_FOOTER_HEIGHT: f32 = BUTTON_HEIGHT + 12.0;

/// The band along the bottom of the preview box: how many items are selected,
/// and which of them the rename changes.
/// Styled like the Folder and String tables' footers, and joined to the box
/// above it.
fn draw_selection_footer(
    ui: &mut Ui,
    selected: usize,
    folders: usize,
    tags: usize,
    invalid: usize,
) {
    let plural = |count: usize, one: &str, many: &str| {
        format!("{count} {}", if count == 1 { one } else { many })
    };
    let mut job = egui::text::LayoutJob::default();
    let style = ui.style().clone();
    let mut add = |text: &str, color: Color32| {
        RichText::new(text).color(color).append_to(
            &mut job,
            &style,
            egui::FontSelection::Default,
            egui::Align::Center,
        )
    };
    add(
        &plural(selected, "item selected", "items selected"),
        subtle_dark(),
    );
    add(" · ", subtle_dark());
    let parts: Vec<String> = [(folders, "folder", "folders"), (tags, "tag", "tags")]
        .into_iter()
        .filter(|(count, ..)| *count > 0)
        .map(|(count, one, many)| plural(count, one, many))
        .collect();
    if parts.is_empty() {
        add("nothing to rename yet", subtle_dark());
    } else {
        add(
            &format!("renaming {}", parts.join(" & ")),
            foundation_blue(),
        );
    }
    if invalid > 0 {
        add(" · ", subtle_dark());
        add(
            &plural(invalid, "invalid name", "invalid names"),
            ui.visuals().error_fg_color,
        );
    }
    let background = ui.painter().add(egui::Shape::Noop);
    let footer = egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: 10,
            right: 10,
            top: 6,
            bottom: 6,
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.set_height(BUTTON_HEIGHT);
                ui.add(egui::Label::new(job).truncate());
            });
        });
    // Its top edge lies on the box's bottom border, so the two share one line.
    let rect = footer.response.rect;
    ui.painter().set(
        background,
        egui::epaint::RectShape::new(
            rect.with_min_y(rect.min.y - 1.0),
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: BOX_RADIUS,
                se: BOX_RADIUS,
            },
            foundation_block_bar(),
            Stroke::new(1.0, foundation_block_edge()),
            egui::StrokeKind::Inside,
        ),
    );
}

/// The folder the selection lives in, as a display path under the kit's root:
/// the deepest folder holding every selected item, or the root's own name.
fn selection_folder(items: &[RenameItem], root: &Path) -> String {
    let mut common: Option<PathBuf> = None;
    for parent in items.iter().filter_map(|item| item.path.parent()) {
        common = Some(match common {
            None => parent.to_path_buf(),
            Some(common) => common
                .ancestors()
                .find(|ancestor| parent.starts_with(ancestor))
                .unwrap_or(Path::new(""))
                .to_path_buf(),
        });
    }
    folder_display(&common.unwrap_or_default(), root)
}

pub(in crate::app) struct BulkRenameDialog {
    request: bulk::BulkRequest,
    source_identity: (PathBuf, Option<GameId>),
    items: Vec<RenameItem>,
    occupied: HashSet<String>,
    options: RenameOptions,
    /// The preview rows and the options they were built from. Each frame
    /// reuses them until the options or the occupied names change, so a
    /// selection of thousands of tags is not renamed again every frame.
    preview_cache: Option<(RenameOptions, std::sync::Arc<Vec<PreviewRow>>)>,
    /// The last referrer list that landed, kept while a newer one builds.
    references: Option<RenameReferences>,
    /// The stamp of the last list asked for, built or still building.
    references_for: Option<ReferencesStamp>,
    /// The list being built, until it lands.
    references_job: Option<ReferencesJob>,
    /// Scripts that name the selected tags, checked once in the background.
    scripts: Option<crate::app::tag_ops::script_fixes::ScriptCheck>,
    error: Option<String>,
    focus: bool,
}
impl BulkRenameDialog {
    /// Take the referrer list the worker built, if it has landed and is for
    /// `current` (the stamp the kit is at now); one for an older stamp is
    /// dropped, the newer job being already on its way.
    fn poll_references(&mut self, current: Option<&ReferencesStamp>) {
        let Some(job) = &self.references_job else {
            return;
        };
        match job.receiver.try_recv() {
            Ok(built) => {
                if Some(&job.stamp) == current {
                    self.references = built;
                }
                self.references_job = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.references_job = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }
    /// The preview for the current options, built again only when they (or
    /// the occupied names, which clear the cache) have changed.
    fn preview_rows(&mut self) -> std::sync::Arc<Vec<PreviewRow>> {
        if let Some((options, rows)) = &self.preview_cache
            && *options == self.options
        {
            return rows.clone();
        }
        let rows = std::sync::Arc::new(preview(&self.items, &self.options, &self.occupied));
        self.preview_cache = Some((self.options.clone(), rows.clone()));
        rows
    }
    /// An index refresh that finds or loses a tag advances the generation
    /// without replacing the editing kit.
    /// Stay attached to its stable identity, root and engine; apply revalidates
    /// the selected paths and reference index before changing any files.
    fn kit_index(&self, model: &Model) -> Option<usize> {
        let index = model.kit_index(self.request.stamp.kit)?;
        let source = model.kits[index].source.as_ref()?;
        match &source.source {
            TagSource::LooseFolder { root, game, .. }
                if root == &self.source_identity.0 && game == &self.source_identity.1 =>
            {
                Some(index)
            }
            _ => None,
        }
    }
}

fn insert_token(ui: &Ui, id: egui::Id, text: &mut String, token: &str) {
    let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    let range = state.cursor.char_range();
    let (start, end) = range
        .map(|range| {
            (
                usize::from(range.primary.index.min(range.secondary.index)),
                usize::from(range.primary.index.max(range.secondary.index)),
            )
        })
        .unwrap_or((text.chars().count(), text.chars().count()));
    let byte = |index| {
        text.char_indices()
            .nth(index)
            .map(|(index, _)| index)
            .unwrap_or(text.len())
    };
    text.replace_range(byte(start)..byte(end), token);
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(
            egui::text::CCursor::new(start + token.chars().count()),
        )));
    state.store(ui.ctx(), id);
    ui.memory_mut(|memory| memory.request_focus(id));
}
impl Dialog for BulkRenameDialog {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let mut open = true;
        let previous_options = self.options.clone();
        let rows = self.preview_rows();
        let changes = rows
            .iter()
            .filter(|row| row.changed && row.error.is_none())
            .count();
        let invalid = rows.iter().filter(|row| row.error.is_some()).count();
        let kit_index = self.kit_index(cx.model);
        let mut refreshing_references = false;
        if let Some(index) = kit_index {
            let kit = &cx.model.kits[index];
            let source = kit.source.as_ref().unwrap();
            let stamp = ReferencesStamp::of(kit);
            if let Some(stamp) = &stamp {
                if self.references_for.as_ref() != Some(stamp) {
                    // A job for an older stamp is let go: its result, if it
                    // lands, has no receiver.
                    self.references_job = RenameReferences::spawn(&self.items, source, stamp.clone(), cx.egui);
                    self.references_for = Some(stamp.clone());
                }
            } else {
                // Keep the last known list while a new index is being built.
                self.references_for = None;
                self.references_job = None;
            }
            self.poll_references(stamp.as_ref());
            refreshing_references = source.reverse_dependencies.is_none()
                || kit.index_jobs.building_references
                || (self.references.is_some() && self.references_job.is_some());
        } else {
            self.references = None;
            self.references_for = None;
            self.references_job = None;
        }
        // Every tag in the selection could get a new path. The new names are
        // still being typed, so the rows say how many paths each script has.
        let items = &self.items;
        let scripts = if kit_index.is_some() {
            crate::app::tag_ops::script_fixes::ScriptCheck::rows_for(
                &mut self.scripts,
                cx,
                self.request.stamp.kit,
                |entries| {
                    // Every selected item's key starts with this, so an entry
                    // whose path does not is under none of them and is passed
                    // over without walking its components against each item:
                    // that walk, over every entry, was 5-7 ms of the dialog's
                    // first draw on Reach's 62,016 tags (WP04a-14).
                    let keys: Vec<String> = items.iter().map(|item| path_key(&item.path)).collect();
                    let common = common_prefix(keys.iter().map(String::as_str));
                    crate::core::script_paths::ScriptChanges::renaming(entries.iter().filter_map(
                        |entry| match &entry.location {
                            TagEntryLocation::LooseFile(path)
                                if path.to_str().is_none_or(|text| starts_with_key(text, common))
                                    && items.iter().any(|item| path.starts_with(&item.path)) =>
                            {
                                Some((entry.display_path.as_str(), None))
                            }
                            _ => None,
                        },
                    ))
                },
            )
        } else {
            ScriptRows::default()
        };
        let dirty = kit_index.is_some_and(|index| {
            cx.model.kits[index]
                .parsed_tags
                .values()
                .any(|doc| doc.dirty.is_set())
        });
        let game = self.source_identity.1;
        let folder = selection_folder(&self.items, &self.source_identity.0);
        let modal = egui::Modal::new(egui::Id::unique("bulk_rename_items"))
            .frame(egui::Frame::window(&cx.egui.global_style()))
            .show(cx.egui, |ui| {
                if WindowHeader::new("Bulk Rename").icon(ButtonIcon::Rename).close(&mut open)
                    .help("About Renaming", egui::Id::unique("bulk_rename_about"))
                    .width(window_width(cx.egui, 880.0)).no_gap().draw(ui)
                {
                    cx.send(crate::app::help::HelpCommand::ShowDocSection(
                        crate::app::help::RENAMING_HELP_SECTION,
                    ));
                }
                // The folder being renamed in.
                draw_folder_band(ui, &folder);
                ui.add_space(14.0);
                padded_body(ui, |ui| {
                    let body_height =
                        (window_work_area(cx.egui).height() - 260.0).clamp(300.0, 440.0);
                    let gap = 20.0;
                    let column_width = ((ui.available_width() - gap) / 2.0).floor();
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        // Left: Find and Replace With, then the references to fix.
                        ui.allocate_ui_with_layout(
                            Vec2::new(column_width, body_height),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(column_width);
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let find_id =
                                    egui::Id::unique(("bulk_rename_find", self.request.stamp.kit));
                                let replace_id = egui::Id::unique((
                                    "bulk_rename_replace",
                                    self.request.stamp.kit,
                                ));
                                ui.label("Find");
                                ui.add(
                                    crate::app::ui_kit::singleline_text_edit(
                                        &mut self.options.find,
                                    )
                                    .id(find_id)
                                    .desired_width(f32::INFINITY)
                                    .font(egui::TextStyle::Monospace),
                                );
                                if ui
                                    .button("Current Name")
                                    .on_hover_text("Insert {name}, the current name, into Find")
                                    .clicked()
                                {
                                    insert_token(ui, find_id, &mut self.options.find, "{name}");
                                }
                                ui.add_space(8.0);
                                ui.label("Replace With");
                                let replace = ui.add(
                                    crate::app::ui_kit::singleline_text_edit(
                                        &mut self.options.replacement,
                                    )
                                    .id(replace_id)
                                    .desired_width(f32::INFINITY)
                                    .font(egui::TextStyle::Monospace),
                                );
                                if self.focus {
                                    replace.request_focus();
                                    self.focus = false;
                                }
                                if ui
                                    .button("Current Name")
                                    .on_hover_text(
                                        "Insert {name}, the current name, into Replace With",
                                    )
                                    .clicked()
                                {
                                    insert_token(
                                        ui,
                                        replace_id,
                                        &mut self.options.replacement,
                                        "{name}",
                                    );
                                }
                                if let Some(error) = &self.error {
                                    ui.colored_label(ui.visuals().error_fg_color, error);
                                }
                                if kit_index.is_none() {
                                    ui.colored_label(
                                        ui.visuals().error_fg_color,
                                        "The workspace changed. Reopen Rename for this selection.",
                                    );
                                }
                                ui.add_space(12.0);
                                let remaining = ui.available_rect_before_wrap().height().max(120.0);
                                RenameReferences::draw(
                                    ui,
                                    self.references.as_ref(),
                                    &scripts,
                                    refreshing_references,
                                    game,
                                    remaining,
                                );
                            },
                        );
                        // Right: each item's Original name beside its Rename result.
                        ui.allocate_ui_with_layout(
                            Vec2::new(column_width, body_height),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(column_width);
                                ui.spacing_mut().item_spacing.y = 0.0;
                                let square_bottom = egui::CornerRadius {
                                    nw: BOX_RADIUS,
                                    ne: BOX_RADIUS,
                                    sw: 0,
                                    se: 0,
                                };
                                framed_box(
                                    ui,
                                    body_height - SELECTION_FOOTER_HEIGHT,
                                    square_bottom,
                                    |ui| {
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        let width = ui.available_width();
                                        let column = rename_table_header(ui, width);
                                        let list_height =
                                            ui.available_height().max(PREVIEW_ROW_HEIGHT);
                                        ScrollArea::vertical()
                                            .id_salt("rename_preview")
                                            .max_height(list_height)
                                            .auto_shrink([false, false])
                                            .show_rows(
                                                ui,
                                                PREVIEW_ROW_HEIGHT,
                                                rows.len(),
                                                |ui, visible| {
                                                    ui.spacing_mut().item_spacing.y = 0.0;
                                                    for index in visible {
                                                        let item = &self.items[index];
                                                        let row = &rows[index];
                                                        let label = row
                                                            .error
                                                            .as_deref()
                                                            .map(str::to_owned)
                                                            .unwrap_or_else(|| {
                                                                row.target
                                                                    .file_name()
                                                                    .unwrap_or_default()
                                                                    .to_string_lossy()
                                                                    .into_owned()
                                                            });
                                                        let color = if row.error.is_some() {
                                                            ui.visuals().error_fg_color
                                                        } else if row.changed {
                                                            foundation_blue()
                                                        } else {
                                                            subtle_dark()
                                                        };
                                                        let icon = if item.is_folder() {
                                                            RowIcon::Folder
                                                        } else {
                                                            RowIcon::Tag(item.group_tag)
                                                        };
                                                        let original = item
                                                            .path
                                                            .file_name()
                                                            .unwrap_or_default()
                                                            .to_string_lossy()
                                                            .into_owned();
                                                        rename_table_row(
                                                            ui,
                                                            width,
                                                            column,
                                                            icon,
                                                            game,
                                                            RenameCells {
                                                                original: &original,
                                                                original_hover: &item.path.display().to_string(),
                                                                renamed: &label,
                                                                color,
                                                            },
                                                        );
                                                    }
                                                },
                                            );
                                    },
                                );
                                let renaming = |folders: bool| {
                                    rows.iter()
                                        .zip(&self.items)
                                        .filter(|(row, item)| {
                                            row.changed
                                                && row.error.is_none()
                                                && item.is_folder() == folders
                                        })
                                        .count()
                                };
                                draw_selection_footer(
                                    ui,
                                    rows.len(),
                                    renaming(true),
                                    renaming(false),
                                    invalid,
                                );
                            },
                        );
                    });
                });
                ui.add_space(12.0);
                popup_footer(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if icon_text_button(ui, ButtonIcon::Clear, "Cancel", true).clicked() {
                                open = false;
                            }
                            let rename = icon_text_button(
                                ui,
                                ButtonIcon::Rename,
                                if dirty {
                                    "Save All and Rename"
                                } else {
                                    "Rename"
                                },
                                invalid == 0
                                    && changes > 0
                                    && kit_index.is_some()
                                    && !scripts.checking,
                            );
                            let rename = if invalid > 0 {
                                rename.on_disabled_hover_text(format!(
                                    "{invalid} invalid {}; see the Rename column",
                                    if invalid == 1 { "name" } else { "names" }
                                ))
                            } else if scripts.checking {
                                rename.on_disabled_hover_text(ScriptRows::WAITING)
                            } else {
                                rename
                            };
                            if rename.clicked() {
                                cx.send(BrowserCommand::ApplyBulkRename { save: dirty });
                            }
                        });
                    });
                });
            });
        if previous_options != self.options {
            self.error = None;
        }
        open && !modal.should_close()
    }
}

impl Baboon {
    pub(in crate::app) fn open_bulk_rename(&mut self, request: bulk::BulkRequest) {
        let result: Result<_, String> = (|| {
            let index = self
                .model
                .resolve_stamp(request.stamp)
                .ok_or("The workspace changed; select the items again")?;
            if self.model.editing_kit_is_read_only(index) {
                return Err("This editing kit is read-only".into());
            }
            let source = self.model.kits[index]
                .source
                .as_ref()
                .ok_or("No workspace is loaded")?;
            let TagSource::LooseFolder { root, game, .. } = &source.source else {
                return Err("Bulk rename requires loose tags and folders".into());
            };
            let naming = TagNaming::of(*game);
            let mut items = Vec::new();
            for key in &request.keys {
                let folder = key.strip_prefix(FOLDER_PANE_PREFIX);
                if folder.is_some() && naming == TagNaming::GroupFolder {
                    return Err(GROUP_FOLDER_MESSAGE.into());
                }
                // Nothing to split off either name.
                let whole = folder.is_some() || naming == TagNaming::GroupFolder;
                let (path, group_tag) = if let Some(path) = folder {
                    (root.join(tag_path::to_relative(path)), None)
                } else {
                    match source.entry_for_key(key) {
                        Some(entry) => match &entry.location {
                            TagEntryLocation::LooseFile(path) => {
                                (path.clone(), Some(entry.group_tag))
                            }
                            _ => return Err("Every selected item must support Rename".into()),
                        },
                        None => return Err("Every selected item must support Rename".into()),
                    }
                };
                if path == *root || !path.starts_with(root) || !path.exists() {
                    return Err("A selected path is invalid or missing".into());
                }
                let stem = if whole {
                    path.file_name()
                } else {
                    path.file_stem()
                }
                .ok_or("A selected item has no name")?
                .to_string_lossy()
                .into_owned();
                let extension = if whole {
                    None
                } else {
                    path.extension().map(std::ffi::OsStr::to_os_string)
                };
                items.push(RenameItem {
                    path,
                    stem,
                    extension,
                    group_tag,
                    naming,
                });
            }
            if items.is_empty() {
                return Err("Select items to rename".into());
            }
            // Refused here, as the worker would refuse it after the dialog
            // closed and took the typed pattern with it. Folders are the
            // items with no group.
            let nested = items.iter().any(|item| {
                items.iter().any(|folder| {
                    folder.group_tag.is_none() && folder.path != item.path && item.path.starts_with(&folder.path)
                })
            });
            if nested {
                return Err("Select either a folder or its contents, not both".into());
            }
            let occupied = occupied_names(&items)?;
            Ok(BulkRenameDialog {
                request,
                source_identity: (root.clone(), *game),
                items,
                occupied,
                options: RenameOptions::default(),
                preview_cache: None,
                references: None,
                scripts: None,
                references_for: None,
                references_job: None,
                error: None,
                focus: true,
            })
        })();
        match result {
            Ok(dialog) => self.dialogs.open(dialog),
            Err(error) => self.model.warning(error),
        }
    }
    pub(in crate::app) fn apply_bulk_rename(&mut self, save: bool, _ctx: &egui::Context) {
        let result = (|| {
            let dialog = self
                .dialogs
                .get::<BulkRenameDialog>()
                .ok_or("Rename dialog closed")?;
            let request = dialog.request.clone();
            let items = dialog.items.clone();
            let options = dialog.options.clone();
            let index = dialog
                .kit_index(&self.model)
                .ok_or("The workspace changed; select the items again")?;
            if self.tag_ops.folder_refactor.is_some() {
                return Err("A file operation is already running".into());
            }
            if self.model.editing_kit_is_read_only(index) {
                return Err("This editing kit is read-only".into());
            }
            self.focus_kit(index);
            let rows = preview(&items, &options, &occupied_names(&items)?);
            if let Some(error) = rows.iter().find_map(|row| row.error.clone()) {
                return Err(error);
            }
            let roots: Vec<_> = items
                .iter()
                .zip(&rows)
                .filter(|(_, row)| row.changed)
                .map(|(item, row)| (item.path.clone(), row.target.clone()))
                .collect();
            if roots.is_empty() {
                return Err("No names would change".into());
            }
            let dirty: Vec<_> = self.model.kits[index]
                .parsed_tags
                .iter()
                .filter(|(_, doc)| doc.dirty.is_set())
                .map(|(key, _)| key.clone())
                .collect();
            if !dirty.is_empty() && !save {
                return Err("Save unsaved tags before renaming; use Save All and Rename".into());
            }
            for key in dirty {
                self.save_tag_by_key(&key)?;
            }
            let source = self.model.source().ok_or("Workspace closed")?;
            let TagSource::LooseFolder { root, game, .. } = &source.source else {
                return Err("Bulk rename requires a loose editing kit".into());
            };
            let root = root.clone();
            let game = *game;
            let entries = source.shared_full_entry_set();
            let names = self.model.names().clone();
            let dependencies = source.reverse_dependencies.clone();
            let context = self.new_merge_context();
            let tx = self.tx.clone();
            let stamp = self.model.kit_stamp();
            let pane = request.pane;
            // A new file operation: the last import can no longer be undone.
            self.forget_import_undo();
            self.tag_ops.folder_refactor = Some(FolderRefactorUiState {
                kind: crate::app::shell::LockKind::Folder,
                label: "Renaming Items".into(),
                phase: "Checking references".into(),
                progress: None,
            });
            self.dialogs.close::<BulkRenameDialog>();
            self.spawn_job(
                move || WorkerMessage::BrowserBulkFinished {
                    stamp,
                    result: folder_merge_ops::run_renames_in(
                        crate::app::tag_ops::refactor::RefactorSnapshot {
                            root: &root,
                            names: &names,
                            game,
                            all_entries: entries,
                            reverse_dependencies: dependencies.map(std::sync::Arc::unwrap_or_clone),
                        },
                        &roots,
                        &context,
                        &tx,
                    )
                    .map(|done| Box::new(bulk::BulkOutcome {
                        note: None,
                        done,
                        pane,
                        completed: Vec::new(),
                        deleted: Vec::new(),
                        deleted_folders: Vec::new(),
                        changes: Vec::new(),
                        renamed: true,
                    })),
                },
                move |_| WorkerMessage::BrowserBulkFinished {
                    stamp,
                    result: Err("Bulk rename worker crashed".into()),
                },
            );
            Ok(())
        })();
        if let Err(error) = result {
            if let Some(dialog) = self.dialogs.get_mut::<BulkRenameDialog>() {
                if let Ok(occupied) = occupied_names(&dialog.items) {
                    dialog.occupied = occupied;
                    dialog.preview_cache = None;
                }
                dialog.error = Some(error);
            } else {
                self.model.error(error);
            }
        }
    }
}

#[cfg(test)]
impl BulkRenameDialog {
    pub(in crate::app) fn for_smoke(stamp: KitStamp) -> Self {
        let items = ["rifle.model", "rifle.render_model"]
            .into_iter()
            .map(|leaf| {
                let path = PathBuf::from("tags").join(leaf);
                RenameItem {
                    stem: path.file_stem().unwrap().to_string_lossy().into_owned(),
                    extension: path.extension().map(std::ffi::OsStr::to_os_string),
                    group_tag: None,
                    naming: TagNaming::Extension,
                    path,
                }
            })
            .collect();
        Self {
            request: bulk::BulkRequest {
                destination: None,
                stamp,
                pane: String::new(),
                keys: Vec::new(),
                action: BulkAction::Rename,
            },
            source_identity: (PathBuf::from("tags"), None),
            items,
            occupied: HashSet::new(),
            options: RenameOptions::default(),
            preview_cache: None,
            references: None,
            scripts: None,
            references_for: None,
            references_job: None,
            error: None,
            focus: true,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::loose_fixture::*;

    /// A link row (the Content Explorer's lists) answers a click anywhere on
    /// it, not only on its text; a plain item row has nothing to click.
    #[test]
    fn a_link_row_answers_a_click_across_its_width() {
        let ctx = egui::Context::default();
        let frame = |events: Vec<egui::Event>| {
            let mut clicked = false;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 200.0),
                )),
                events,
                ..Default::default()
            };
            let _ = crate::app::run_ui_test(&ctx, input, |ui| {
                clicked = draw_link_row(
                    ui,
                    RowIcon::Tag(None),
                    None,
                    "objects\\weapons\\rifle.weapon",
                    "Explore",
                    28.0,
                );
            });
            clicked
        };
        assert!(!frame(Vec::new()));
        // Well right of the text, still on the row.
        let point = egui::pos2(380.0, 20.0);
        let press = |pressed| egui::Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        assert!(!frame(vec![egui::Event::PointerMoved(point), press(true)]));
        assert!(
            frame(vec![press(false)]),
            "a click on the row's empty end opens it"
        );
    }
    /// The referring tags the dialog lists in its count.
    /// Draw frames until the dialog's referrer list has landed (its worker
    /// is done), and hand back the frame that showed it.
    fn frame_until_references_land(driver: &mut PromptDriver, app: &mut Baboon) -> Vec<(String, egui::Rect)> {
        let started = std::time::Instant::now();
        loop {
            let page = driver.frame(app, Vec::new());
            let building = app.dialogs.get::<BulkRenameDialog>().is_some_and(|dialog| dialog.references_job.is_some());
            if !building {
                return page;
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(10), "the referrer list never landed");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// The dialog's first draw starts the referrer list on a worker and
    /// returns without it, saying it is not ready; a later frame shows it.
    /// Built in the draw, it held the UI thread 11-28 ms on Reach's kit
    /// (WP04a-14).
    #[test]
    fn the_referrer_list_is_built_on_a_worker_and_lands_later() {
        let kit = LooseKit::new("bulk-rename-references-worker", "halo3_mcc");
        let group = group_tag(kit.game, "render_model");
        kit.write_mcc("crate", "render_model", |_| {});
        kit.write_mcc("user", "model", |tag| set_reference(tag, "render model", group, "crate"));
        let mut app = app();
        kit.install_indexed(&mut app);
        app.begin_browser_bulk("pane".into(), vec![kit.key("crate.render_model")], BulkAction::Rename, &ctx());
        let mut driver = PromptDriver::new();
        let spawned = crate::app::shell::workers_spawned_on_this_thread();
        // The window lays itself out unseen on its first frame, so that frame
        // paints nothing, but it does start the build.
        driver.frame(&mut app, Vec::new());
        let dialog = app.dialogs.get_mut::<BulkRenameDialog>().unwrap();
        assert!(
            crate::app::shell::workers_spawned_on_this_thread() > spawned,
            "the first draw spawns the build"
        );
        assert!(dialog.references.is_none(), "the first draw does not build the list itself");
        // Hold the worker's result back for one frame, so that frame is drawn
        // before it lands whatever the worker's speed.
        let (_held, waiting) = std::sync::mpsc::channel();
        let job = dialog.references_job.as_mut().expect("the build is under way");
        let receiver = std::mem::replace(&mut job.receiver, waiting);
        let pending = driver.frame(&mut app, Vec::new());
        assert!(
            pending.iter().any(|(text, _)| text.contains("Reference list is not ready yet")),
            "{pending:?}"
        );
        app.dialogs.get_mut::<BulkRenameDialog>().unwrap().references_job.as_mut().unwrap().receiver = receiver;
        let page = frame_until_references_land(&mut driver, &mut app);
        assert!(page.iter().any(|(text, _)| text == "1 Reference to Fix"), "{page:?}");
        assert!(known_references(&app).iter().any(|path| path == "user.model"));
        // The same stamp starts nothing more.
        let spawned = crate::app::shell::workers_spawned_on_this_thread();
        driver.frame(&mut app, Vec::new());
        assert_eq!(crate::app::shell::workers_spawned_on_this_thread(), spawned, "no new build for the same index");
    }

    /// A list built for an older stamp is dropped when it lands: only the
    /// one asked for last is shown. Older is also an index that one tag's
    /// references were changed in, which moves nothing else.
    #[test]
    fn a_referrer_list_for_an_older_stamp_is_dropped() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let built = || RenameReferences { complete: true, paths: vec![("old.model".to_owned(), 0)], inside: Vec::new() };
        let mut index = std::sync::Arc::new(TagDependencies::default());
        let stamp = |index: &std::sync::Arc<TagDependencies>| ReferencesStamp {
            generation: 1,
            building: false,
            index: std::sync::Arc::downgrade(index),
            entries: 1,
            complete_scan: true,
        };
        let older = stamp(&index);
        assert!(older == stamp(&index), "an index left alone is the same one");
        std::sync::Arc::make_mut(&mut index).set_tag_dependencies("user".to_owned(), Vec::new());
        let current = stamp(&index);
        let mut dialog = BulkRenameDialog::for_smoke(app().model.kit_stamp());
        dialog.references_job = Some(ReferencesJob { stamp: older, receiver });
        sender.send(Some(built())).unwrap();
        dialog.poll_references(Some(&current));
        assert!(dialog.references.is_none() && dialog.references_job.is_none(), "the older list is dropped");

        let (sender, receiver) = std::sync::mpsc::channel();
        dialog.references_job = Some(ReferencesJob { stamp: current.clone(), receiver });
        dialog.poll_references(Some(&current));
        assert!(dialog.references_job.is_some(), "a job that has not landed is kept");
        sender.send(Some(built())).unwrap();
        dialog.poll_references(Some(&current));
        assert!(dialog.references.is_some() && dialog.references_job.is_none(), "the current list is taken");
    }

    fn known_references(app: &Baboon) -> Vec<String> {
        app.dialogs
            .get::<BulkRenameDialog>()
            .unwrap()
            .references
            .as_ref()
            .map(|references| {
                references
                    .paths
                    .iter()
                    .map(|(path, _)| path.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
    fn item(path: PathBuf) -> RenameItem {
        RenameItem {
            stem: path.file_stem().unwrap().to_string_lossy().into_owned(),
            extension: path.extension().map(std::ffi::OsStr::to_os_string),
            group_tag: None,
            naming: TagNaming::Extension,
            path,
        }
    }
    #[test]
    fn the_preview_is_built_again_only_when_the_options_or_occupied_names_change() {
        let mut dialog = BulkRenameDialog::for_smoke(app().model.kit_stamp());
        let first = dialog.preview_rows();
        let again = dialog.preview_rows();
        assert!(
            std::sync::Arc::ptr_eq(&first, &again),
            "unchanged options reuse the rows of the last frame"
        );
        dialog.options.replacement = "old_{name}".into();
        let renamed = dialog.preview_rows();
        assert!(!std::sync::Arc::ptr_eq(&first, &renamed));
        assert!(renamed.iter().all(|row| row.changed && row.error.is_none()));
        assert!(renamed[0].target.ends_with("old_rifle.model"));
        // A refreshed occupied set clears the cache, so a name taken since
        // the dialog opened is refused on the next frame.
        dialog.occupied = HashSet::from([path_key(Path::new("tags").join("old_rifle.model").as_path())]);
        dialog.preview_cache = None;
        let refused = dialog.preview_rows();
        assert!(refused[0].error.is_some());
    }
    /// A 1999 tag's file has no extension: a dot is part of its name, which
    /// has to fit its header.
    #[test]
    fn a_1999_tags_whole_file_name_is_renamed() {
        let items = ["st.marcus", "h warthog pickup"].map(|name| RenameItem {
            path: Path::new("models").join(name),
            stem: name.to_owned(),
            extension: None,
            group_tag: Some(u32::from_be_bytes(*b"mode")),
            naming: TagNaming::GroupFolder,
        });
        assert!(items.iter().all(|item| !item.is_folder()));
        let named = |replacement: &str| {
            let options = RenameOptions { replacement: replacement.into(), ..Default::default() };
            preview(&items, &options, &HashSet::new())
        };
        let rows = named("new.{name}");
        assert!(rows.iter().all(|row| row.changed && row.error.is_none()));
        assert_eq!(rows[0].target, Path::new("models").join("new.st.marcus"));
        let rows = named("{name}, which is longer");
        assert!(rows[0].error.is_none(), "26 bytes");
        assert!(rows[1].error.as_deref().is_some_and(|error| error.contains("at most 31 bytes")), "33 bytes");
    }
    #[test]
    fn shared_stems_keep_extensions_and_parent_folders() {
        let items = vec![
            item("ui/banshee.new_hud_definition".into()),
            item("ui/banshee.weapon".into()),
        ];
        let settings = RenameOptions {
            replacement: "test_{name}_rebalance".into(),
            ..Default::default()
        };
        let rows = preview(&items, &settings, &HashSet::new());
        assert!(rows.iter().all(|row| row.changed && row.error.is_none()));
        assert_eq!(
            rows[0].target,
            PathBuf::from("ui/test_banshee_rebalance.new_hud_definition")
        );
        assert_eq!(
            rows[1].target,
            PathBuf::from("ui/test_banshee_rebalance.weapon")
        );
        let rows = preview(
            &items,
            &RenameOptions {
                replacement: "new_common_name".into(),
                ..Default::default()
            },
            &HashSet::new(),
        );
        assert!(rows.iter().all(|row| row.error.is_none()));
    }
    #[test]
    fn current_names_are_not_reparsed_and_number_tokens_are_rejected() {
        assert_eq!(
            template("prefix_{name}", "literal{n}").unwrap(),
            "prefix_literal{n}"
        );
        assert_eq!(template("{{name}}", "ignored").unwrap(), "{name}");
        for token in ["{n}", "{N}", "{typo}"] {
            assert!(template(token, "name").is_err());
        }
    }

    #[test]
    fn replacement_is_literal_ignores_case_and_leaves_unmatched_names_alone() {
        let items = vec![item("old_old.model".into()), item("other.model".into())];
        let rows = preview(
            &items,
            &RenameOptions {
                find: "old".into(),
                replacement: "new".into(),
            },
            &HashSet::new(),
        );
        assert_eq!(rows[0].target, PathBuf::from("new_new.model"));
        assert!(!rows[1].changed);
        let rows = preview(
            &items,
            &RenameOptions {
                find: "OLD".into(),
                replacement: "new".into(),
            },
            &HashSet::new(),
        );
        assert_eq!(
            rows[0].target,
            PathBuf::from("new_new.model"),
            "Find ignores letter case"
        );
        assert_eq!(
            replace_literal("ÉQUIPE_équipe", "équipe", "team"),
            "team_team"
        );
        assert_eq!(replace_literal("a.b_a_b", "a.b", "new"), "new_a_b");
        assert_eq!(replace_literal("old", "old", "$1"), "$1");
    }
    #[test]
    fn finding_the_current_name_renames_whole_names_and_empty_find_changes_nothing() {
        let items = vec![item("crate.model".into()), item("Barrel.model".into())];
        let options = |find: &str, replacement: &str| RenameOptions {
            find: find.into(),
            replacement: replacement.into(),
        };
        // The defaults change nothing until Replace With does.
        assert!(
            preview(&items, &RenameOptions::default(), &HashSet::new())
                .iter()
                .all(|row| !row.changed && row.error.is_none())
        );
        let rows = preview(&items, &options("{name}", "old_{name}"), &HashSet::new());
        assert_eq!(rows[0].target, PathBuf::from("old_crate.model"));
        assert_eq!(rows[1].target, PathBuf::from("old_Barrel.model"));
        // {name} in Find is the literal current name, so it can sit inside other text.
        let rows = preview(&items, &options("{name}", "{name}_{name}"), &HashSet::new());
        assert_eq!(rows[0].target, PathBuf::from("crate_crate.model"));
        assert!(
            preview(&items, &options("", "anything"), &HashSet::new())
                .iter()
                .all(|row| !row.changed && row.error.is_none())
        );
        assert!(
            preview(&items, &options("{typo}", "x"), &HashSet::new())
                .iter()
                .all(|row| row.error.is_some())
        );
    }
    #[test]
    fn collisions_and_invalid_names_disable_apply_without_suffixing() {
        let items = vec![item("a.model".into()), item("b.model".into())];
        let rows = preview(
            &items,
            &RenameOptions {
                replacement: "same".into(),
                ..Default::default()
            },
            &HashSet::new(),
        );
        assert!(rows.iter().all(|row| row.error.is_some()));
        for name in ["../escape", "bad.name", "CON", ""] {
            assert!(
                preview(
                    &items,
                    &RenameOptions {
                        replacement: name.into(),
                        ..Default::default()
                    },
                    &HashSet::new()
                )
                .iter()
                .all(|row| row.error.is_some())
            );
        }
        let occupied = HashSet::from([path_key(Path::new("TAKEN.model"))]);
        assert!(
            preview(
                &items[..1],
                &RenameOptions {
                    replacement: "taken".into(),
                    ..Default::default()
                },
                &occupied
            )[0]
            .error
            .is_some()
        );
        assert!(
            preview(
                &items[..1],
                &RenameOptions {
                    replacement: "A".into(),
                    ..Default::default()
                },
                &HashSet::new()
            )[0]
            .error
            .is_some()
        );
    }
    #[test]
    fn reference_preview_includes_all_selected_roots_before_names_change() {
        let kit = LooseKit::new("rename-reference-preview", "halo3_mcc");
        for path in ["group/a", "b"] {
            kit.write_mcc(path, "render_model", |_| {});
        }
        for path in ["group/internal", "outside/shared", "outside/only_b"] {
            kit.write_mcc(path, "model", |_| {});
        }
        let mut source = kit.source();
        assert!(RenameReferences::new(&[], &source).is_none());
        // The preview consumes the reference catalogue, independently of how
        // many fields in a referring tag point at each target.
        let group = group_tag(kit.game, "render_model");
        let dependency = |path: &str| crate::core::source::TagDependency {
            group_tag: group,
            rel_path: path.into(),
        };
        let mut index = kit.index();
        index.set_tag_dependencies(kit.key("group/internal.model"), [dependency(r"group\a")]);
        index.set_tag_dependencies(
            kit.key("outside/shared.model"),
            [dependency(r"group\a"), dependency("b")],
        );
        index.set_tag_dependencies(kit.key("outside/only_b.model"), [dependency("b")]);
        source.reverse_dependencies = Some(std::sync::Arc::new(index));
        let items = vec![
            RenameItem {
                path: kit.path("group"),
                stem: "group".into(),
                extension: None,
                group_tag: None,
                naming: TagNaming::Extension,
            },
            item(kit.path("b.render_model")),
        ];
        let references = RenameReferences::new(&items, &source).unwrap();
        assert!(references.complete);
        assert_eq!(
            references.inside,
            [2, 0],
            "the folder's two tags get new paths; a selected tag counts none"
        );
        assert_eq!(
            folder_tags_note(1, "renamed folders"),
            "Includes references to 1 tag within renamed folders that will now have a new path."
        );
        assert_eq!(
            folder_tags_note(4, "renamed folders"),
            "Includes references to 4 tags within renamed folders that will now have new paths."
        );
        assert_eq!(
            references
                .paths
                .iter()
                .map(|(path, _)| path.as_str())
                .collect::<Vec<_>>(),
            [
                r"group\internal.model",
                r"outside\only_b.model",
                r"outside\shared.model"
            ]
        );
        std::sync::Arc::make_mut(source.reverse_dependencies.as_mut().unwrap())
            .clear_tag(&kit.key("outside/only_b.model"));
        assert!(!RenameReferences::new(&items, &source).unwrap().complete);
    }

    fn run(
        kit: &LooseKit,
        roots: &[(PathBuf, PathBuf)],
    ) -> Result<crate::app::shell::FolderRefactorFinished, String> {
        let (tx, _rx) = mpsc::channel();
        let context = folder_merge_ops::MergeContext {
            recovery: Err("Rename must not overwrite anything".into()),
            control: Arc::new(crate::app::tag_ops::folder_merge_review::MergeControl::default()),
            data: None,
        };
        folder_merge_ops::run_renames_in(
            crate::app::tag_ops::refactor::RefactorSnapshot {
                root: &kit.root.clone(),
                names: &kit.names(),
                game: Some(kit.game_id()),
                all_entries: kit.entries().into(),
                reverse_dependencies: Some(kit.index()),
            },
            roots,
            &context,
            &tx,
        )
    }
    #[test]
    fn renaming_shared_stems_updates_internal_and_external_references_as_one_batch() {
        let kit = LooseKit::new("bulk-rename-shared-stems", "halo3_mcc");
        let group = group_tag(kit.game, "render_model");
        kit.write_mcc("objects/crate", "render_model", |_| {});
        kit.write_mcc("objects/crate", "model", |tag| {
            set_reference(tag, "render model", group, "objects\\crate")
        });
        kit.write_mcc("other/uses_crate", "model", |tag| {
            set_reference(tag, "render model", group, "objects\\crate")
        });
        let roots = vec![
            (
                kit.path("objects/crate.model"),
                kit.path("objects/new_crate.model"),
            ),
            (
                kit.path("objects/crate.render_model"),
                kit.path("objects/new_crate.render_model"),
            ),
        ];
        let done = run(&kit, &roots).unwrap();
        assert_eq!(done.old_to_new_keys.len(), 2);
        assert!(done.status.starts_with("Renamed"));
        assert!(!kit.path("objects/crate.model").exists());
        for name in ["objects/new_crate.model", "other/uses_crate.model"] {
            assert_eq!(
                reference_of(&TagFile::read(kit.path(name)).unwrap(), "render model").as_deref(),
                Some("objects\\new_crate")
            );
        }
    }
    #[test]
    fn a_rename_collision_never_merges_folders_or_overwrites_files() {
        let kit = LooseKit::new("bulk-rename-collision", "halo3_mcc");
        kit.write_mcc("original/a", "model", |_| {});
        kit.write_mcc("existing/b", "model", |_| {});
        let before = std::fs::read(kit.path("original/a.model")).unwrap();
        let error = run(&kit, &[(kit.path("original"), kit.path("existing"))])
            .err()
            .unwrap();
        assert!(error.contains("already exists"));
        assert_eq!(std::fs::read(kit.path("original/a.model")).unwrap(), before);
        assert!(!kit.path("existing/a.model").exists());
    }
    /// A folder selected with something inside it is refused before the
    /// dialog opens, not after the typed pattern is gone.
    #[test]
    fn renaming_a_folder_with_its_contents_is_refused_up_front() {
        let kit = LooseKit::new("bulk-rename-nested", "halo3_mcc");
        kit.write_mcc("props/crate", "model", |_| {});
        let mut app = app();
        kit.install(&mut app);
        let keys = vec![
            folder_pane_key(Path::new("props")),
            kit.key("props\\crate.model"),
        ];
        app.begin_browser_bulk("pane".into(), keys, BulkAction::Rename, &ctx());
        assert!(app.dialogs.get::<BulkRenameDialog>().is_none());
        assert_eq!(app.model.status, "Select either a folder or its contents, not both");
    }

    #[test]
    fn dialog_preview_is_live_and_cancel_changes_nothing() {
        let kit = LooseKit::new("bulk-rename-dialog", "halo3_mcc");
        let group = group_tag(kit.game, "render_model");
        kit.write_mcc("crate", "model", |tag| {
            set_reference(tag, "render model", group, "crate")
        });
        kit.write_mcc("other/uses_crate", "model", |tag| {
            set_reference(tag, "render model", group, "crate")
        });
        kit.write_mcc("crate", "render_model", |_| {});
        let mut app = app();
        kit.install_indexed(&mut app);
        let keys = vec![kit.key("crate.model"), kit.key("crate.render_model")];
        app.begin_browser_bulk("pane".into(), keys, BulkAction::Rename, &ctx());
        let mut driver = PromptDriver::new();
        driver.frame(&mut app, Vec::new());
        let initial = frame_until_references_land(&mut driver, &mut app);
        assert!(
            initial
                .iter()
                .any(|(text, _)| text == "2 References to Fix")
        );
        app.dialogs
            .get_mut::<BulkRenameDialog>()
            .unwrap()
            .options
            .replacement = "prefix_{name}_suffix".into();
        driver.frame(&mut app, Vec::new());
        let page = driver.frame(&mut app, Vec::new());
        for label in [
            "Bulk Rename",
            "Original",
            "Rename",
            "2 References to Fix",
            "prefix_crate_suffix.model",
            "prefix_crate_suffix.render_model",
            "2 items selected · renaming 2 tags",
        ] {
            assert!(
                page.iter().any(|(text, _)| text == label),
                "missing {label}: {page:?}"
            );
        }
        assert!(
            known_references(&app)
                .iter()
                .any(|path| path == r"other\uses_crate.model")
        );
        driver.click(&mut app, "Cancel");
        assert!(app.dialogs.get::<BulkRenameDialog>().is_none());
        assert!(kit.path("crate.model").exists());
        assert!(!kit.path("prefix_crate_suffix.model").exists());
    }
    #[test]
    fn about_opens_renaming_help_above_the_locked_rename_window() {
        let kit = LooseKit::new("bulk-rename-about", "halo3_mcc");
        kit.write_mcc("crate", "model", |_| {});
        let mut app = app();
        kit.install_indexed(&mut app);
        app.begin_browser_bulk(
            "pane".into(),
            vec![kit.key("crate.model")],
            BulkAction::Rename,
            &ctx(),
        );
        let mut driver = PromptDriver::new();
        driver.frame(&mut app, Vec::new());
        // What the header's About button sends.
        app.apply_help_command(crate::app::help::HelpCommand::ShowDocSection(
            crate::app::help::RENAMING_HELP_SECTION,
        ));
        driver.frame(&mut app, Vec::new());
        let page = driver.frame(&mut app, Vec::new());
        let help = app.dialogs.get::<crate::app::help::HelpWindow>().unwrap();
        assert_eq!(help.doc_section.as_deref(), Some("Renaming"));
        assert!(help.above_dialogs);
        assert!(
            page.iter()
                .any(|(text, _)| text.contains("Find and Replace match names only")),
            "Renaming page not shown: {page:?}"
        );
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("baboon_help"));
        assert!(
            driver.ctx.memory(|memory| memory.allows_interaction(layer)),
            "Help is locked under the rename window"
        );
        assert!(
            app.dialogs.get::<BulkRenameDialog>().is_some(),
            "opening About keeps Bulk Rename open"
        );
    }
    #[test]
    fn refresh_tolerance_does_not_allow_a_different_editing_kit_or_engine() {
        let original = LooseKit::new("rename-source-guard", "halo3_mcc");
        let replacement = LooseKit::new("rename-source-replacement", "halo3_mcc");
        original.write_mcc("crate", "model", |_| {});
        replacement.write_mcc("crate", "model", |_| {});
        let mut app = app();
        original.install_indexed(&mut app);
        app.begin_browser_bulk(
            "pane".into(),
            vec![original.key("crate.model")],
            BulkAction::Rename,
            &ctx(),
        );
        app.dialogs
            .get_mut::<BulkRenameDialog>()
            .unwrap()
            .options
            .replacement = "new_{name}".into();
        app.model.kits[0].source = Some(replacement.source());
        app.model.kits[0].entries_changed();
        app.apply_bulk_rename(false, &ctx());
        assert!(app.tag_ops.folder_refactor.is_none());
        assert!(
            app.dialogs
                .get::<BulkRenameDialog>()
                .unwrap()
                .error
                .as_ref()
                .unwrap()
                .contains("workspace changed")
        );
        // The same path reopened with another engine is a different source too.
        let mut source = original.source();
        if let TagSource::LooseFolder { game, .. } = &mut source.source {
            *game = Some(GameId::Halo2);
        }
        app.model.kits[0].source = Some(source);
        app.apply_bulk_rename(false, &ctx());
        assert!(app.tag_ops.folder_refactor.is_none());
        for kit in [&original, &replacement] {
            assert!(kit.path("crate.model").exists());
            assert!(!kit.path("new_crate.model").exists());
        }
    }

    #[test]
    fn index_refresh_keeps_the_reference_list_and_allows_rename_afterward() {
        let kit = LooseKit::new("rename-during-index-refresh", "halo3_mcc");
        let group = group_tag(kit.game, "render_model");
        kit.write_mcc("crate", "render_model", |_| {});
        kit.write_mcc("crate", "model", |tag| {
            set_reference(tag, "render model", group, "crate")
        });
        kit.write_mcc("a_user", "model", |tag| {
            set_reference(tag, "render model", group, "crate")
        });
        kit.write_mcc("b_user", "model", |_| {});
        let mut app = app();
        kit.install_indexed(&mut app);
        let ctx = ctx();
        app.begin_browser_bulk(
            "pane".into(),
            vec![kit.key("crate.model"), kit.key("crate.render_model")],
            BulkAction::Rename,
            &ctx,
        );
        app.dialogs
            .get_mut::<BulkRenameDialog>()
            .unwrap()
            .options
            .replacement = "new_{name}".into();
        let mut driver = PromptDriver::new();
        driver.frame(&mut app, Vec::new());
        frame_until_references_land(&mut driver, &mut app);
        assert!(
            known_references(&app)
                .iter()
                .any(|path| path == "a_user.model")
        );
        // A real periodic refresh patches the references of the tags it read
        // again; with the same entries and as many references as before, that
        // is all that tells the dialog.
        kit.write_mcc("a_user", "model", |_| {});
        kit.write_mcc("b_user", "model", |tag| {
            set_reference(tag, "render model", group, "crate")
        });
        let refreshed = kit.index();
        let entries = kit.entries();
        let touched: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                entry.display_path == "a_user.model" || entry.display_path == "b_user.model"
            })
            .map(|(index, _)| index)
            .collect();
        let dependencies = touched
            .iter()
            .map(|&index| &entries[index])
            .map(|entry| {
                (
                    entry.key.clone(),
                    refreshed.dependencies_of(&entry.key).to_vec(),
                )
            })
            .collect();
        let stamp = app.model.kit_stamp();
        let source_session = app.model.kits[0].source_session;
        let refresh = crate::core::source::EntryIndexRefresh {
            updated: 2,
            touched,
            touched_dependencies: dependencies,
            ..crate::core::source::EntryIndexRefresh::changed(entries)
        };
        app.handle_entry_index_refreshed(
            stamp,
            source_session,
            Ok(crate::app::kits::loading::PreparedEntryIndexRefresh::new(refresh)),
            &ctx,
        );
        // While the new list builds, the last one stays up.
        let page = driver.frame(&mut app, Vec::new());
        assert!(
            page.iter().any(|(text, _)| text == "2 References to Fix"),
            "reference list vanished after refresh: {page:?}"
        );
        let page = frame_until_references_land(&mut driver, &mut app);
        assert!(
            page.iter().any(|(text, _)| text == "2 References to Fix"),
            "reference list vanished after refresh: {page:?}"
        );
        assert!(
            known_references(&app)
                .iter()
                .any(|path| path == "b_user.model")
        );
        assert!(
            !known_references(&app)
                .iter()
                .any(|path| path == "a_user.model")
        );
        assert_eq!(
            app.dialogs
                .get::<BulkRenameDialog>()
                .unwrap()
                .options
                .replacement,
            "new_{name}"
        );
        // While a rebuild is in flight, retain the last known list.
        app.model.kits[0]
            .source
            .as_mut()
            .unwrap()
            .reverse_dependencies = None;
        let page = driver.frame(&mut app, Vec::new());
        assert!(page.iter().any(|(text, _)| text == "2 References to Fix"));
        assert!(
            known_references(&app)
                .iter()
                .any(|path| path == "b_user.model")
        );
        let stamp = app.model.kit_stamp();
        app.handle_reverse_dependencies_built(stamp, refreshed, 0);
        driver.frame(&mut app, Vec::new());
        app.apply_bulk_rename(false, &ctx);
        assert!(
            app.tag_ops.folder_refactor.is_some(),
            "{}",
            app.model.status
        );
        pump_until(&mut app, "rename after index refresh", |app| {
            app.tag_ops.folder_refactor.is_none()
        });
        assert!(kit.path("new_crate.render_model").exists());
        assert_eq!(
            reference_of(
                &TagFile::read(kit.path("b_user.model")).unwrap(),
                "render model"
            )
            .as_deref(),
            Some("new_crate")
        );
    }

    #[test]
    fn mixed_folder_and_tag_rename_preserves_contents_and_rewrites_referrers() {
        let kit = LooseKit::new("rename-mixed-roots", "halo3_mcc");
        let group = group_tag(kit.game, "render_model");
        kit.write_mcc("group/part", "render_model", |_| {});
        kit.write_mcc("loose", "render_model", |_| {});
        kit.write_mcc("outside/uses_group", "model", |tag| {
            set_reference(tag, "render model", group, "group\\part")
        });
        // A reference between two tags inside the renamed folder.
        kit.write_mcc("group/inner/uses_part", "model", |tag| {
            set_reference(tag, "render model", group, "group\\part")
        });
        fs::create_dir_all(kit.path("group/empty")).unwrap();
        fs::write(kit.path("group/note.txt"), "note").unwrap();
        let done = run(
            &kit,
            &[(kit.path("group"), kit.path("new_group")),
                (
                    kit.path("loose.render_model"),
                    kit.path("new_loose.render_model"),
                )],
        )
        .unwrap();
        assert_eq!(
            done.moved_folders,
            vec![(PathBuf::from("group"), PathBuf::from("new_group"))]
        );
        assert!(kit.path("new_group/empty").is_dir());
        assert_eq!(
            fs::read_to_string(kit.path("new_group/note.txt")).unwrap(),
            "note"
        );
        assert_eq!(
            reference_of(
                &TagFile::read(kit.path("outside/uses_group.model")).unwrap(),
                "render model"
            )
            .as_deref(),
            Some("new_group\\part")
        );
        assert_eq!(
            reference_of(
                &TagFile::read(kit.path("new_group/inner/uses_part.model")).unwrap(),
                "render model"
            )
            .as_deref(),
            Some("new_group\\part"),
            "a reference inside the renamed folder follows it too"
        );
    }
    #[test]
    fn rename_completion_keeps_the_new_names_selected_and_remaps_open_tabs() {
        let kit = LooseKit::new("rename-completion", "halo3_mcc");
        kit.write_mcc("crate", "model", |_| {});
        let mut app = app();
        kit.install(&mut app);
        let ctx = ctx();
        app.handle_browser_action(
            BrowserAction::OpenFolderBrowser {
                rel_path: PathBuf::new(),
                label: "Tags".into(),
                open_in_new_tab: true,
            },
            ctx.clone(),
        );
        let pane = app.model.kits[0].current_pane.clone().unwrap();
        let old = kit.key("crate.model");
        let new = crate::core::source::file_entry_key(&kit.path("new_crate.model"));
        let id = app.model.active_kit_id();
        let browser = app.views[id]
            .browser
            .folder_browsers
            .get_mut(&pane)
            .unwrap();
        browser.selection.keys.insert(old.clone());
        browser.selection.focus = Some(old.clone());
        browser.selected_tag = Some(old.clone());
        app.kit_and_view(0).open_tag_pane(&old);
        let stamp = app.model.kit_stamp();
        let done = run(
            &kit,
            &[(kit.path("crate.model"), kit.path("new_crate.model"))],
        )
        .unwrap();
        app.handle_browser_bulk_finished(
            stamp,
            Ok(bulk::BulkOutcome {
                note: None,
                done,
                pane: pane.clone(),
                completed: Vec::new(),
                deleted: Vec::new(),
                deleted_folders: Vec::new(),
                changes: Vec::new(),
                renamed: true,
            }),
            &ctx,
        );
        assert!(app.model.kits[0].open_tabs.contains(&new));
        assert!(!app.model.kits[0].open_tabs.contains(&old));
        assert_eq!(
            app.views[id].browser.folder_browsers[&pane].selection.keys,
            std::collections::BTreeSet::from([new])
        );
    }
    /// The reused key buffer spells each path as `path_key` does, and goes on
    /// to tell different paths apart after holding a longer one.
    #[test]
    fn a_path_key_spelled_in_place_is_the_path_key() {
        let mut key = String::from("left over from a longer path than any below");
        for path in ["Objects/Characters/Elite.biped", "objects\\weapons", "Ünïcode/Ä.bitmap", "", "/Abs/Path"] {
            let path = Path::new(path);
            path_key_into(path, &mut key);
            assert_eq!(key, path_key(path), "{}", path.display());
        }
        path_key_into(Path::new("a/b"), &mut key);
        assert_ne!(key, path_key(Path::new("a/c")));
    }

    /// The ancestors' keys taken as leading parts of a path's key are the
    /// keys of the paths `Path::ancestors` gives; an unusual spelling is left
    /// to `Path::ancestors`.
    #[test]
    fn ancestor_keys_are_leading_parts_of_the_paths_key() {
        let root = std::env::temp_dir().join("Kit Root").join("tags");
        for rel in ["objects/characters/Elite.biped", "a", "Ünï/cödé/x.bitmap"] {
            let path = root.join(rel);
            let key = path_key(&path);
            let ends: Vec<usize> = ancestor_key_ends(&key).expect("a plain absolute path").collect();
            let expected: Vec<String> = path.ancestors().map(path_key).collect();
            let got: Vec<String> = ends.iter().map(|&end| key[..end].to_owned()).collect();
            assert_eq!(got, expected, "{}", path.display());
        }
        for unusual in ["relative/path", "/doubled//sep", "/trailing/", "/dot/./x"] {
            assert!(ancestor_key_ends(&path_key(Path::new(unusual))).is_none(), "{unusual}");
        }
    }

    /// The selection's shared key prefix, and the in-place test of a path
    /// against it, agree with spelling the path's key.
    #[test]
    fn a_path_is_passed_over_only_when_its_key_misses_the_selections_prefix() {
        let keys = [path_key(Path::new("/Kit/Tags/Objects/Elite")), path_key(Path::new("/Kit/Tags/Objects/Grunt.biped"))];
        let common = common_prefix(keys.iter().map(String::as_str));
        assert_eq!(common, path_key(Path::new("/kit/tags/objects/")));
        assert_eq!(common_prefix(["ünï", "üna"].into_iter()), "ün");
        for (text, under) in [("/KIT/tags/objects/elite/x.biped", true), ("/kit/tags/objectsx/y", false), ("/kit/tags/obj", false), ("/kit/other/x", false)] {
            assert_eq!(starts_with_key(text, common), under, "{text}");
            assert_eq!(starts_with_key(text, common), path_key(Path::new(text)).starts_with(common), "{text}");
        }
    }
}
