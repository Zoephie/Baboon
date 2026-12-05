//! A folder's context menu: its actions and the Extract submenu that counts what the folder holds.

use super::*;

/// Shared by hierarchical and flat folder rows; callers supply a node whose
/// entry indices address the supplied list.
pub(in crate::app::browser) fn draw_folder_context_menu_contents(
    ui: &mut Ui,
    node: &TagTreeNode,
    entries: &[TagEntry],
    groups_mode: bool,
    is_container: bool,
    favorite_keys: Option<&HashSet<String>>,
) -> Option<BrowserAction> {
    let mut clicked = None;
    style_tag_context_menu(ui);
    if !groups_mode && favorite_keys.is_some() {
        let favorited = browser_favorite_folders(ui).map(|folders| {
            folders
                .iter()
                .any(|path| paths_match_case_insensitive(path, &node.rel_path))
        });
        if let Some(action) = loose_folder_primary_menu_items(
            ui,
            &node.rel_path,
            &node.label,
            favorited,
            browser_is_folder_pane(ui),
            |ui| folder_extract_menu_button(ui, node, entries, false, false),
        ) {
            clicked = Some(action);
        }
        if let Some(action) = loose_folder_location_menu_items(ui, &node.rel_path, None) {
            clicked = Some(action);
        }
        context_menu_separator(ui);
    }
    // Campaign Evolved folder authoring (Folders mode only — in Groups mode
    // the node path is a group label, not a folder).
    if is_container && !groups_mode {
        let folder_rel = tag_path::relative_tag_path(&node.rel_path);
        let folder_rel = (!folder_rel.is_empty()).then_some(folder_rel);
        if let Some(action) = container_authoring_menu_items(ui, folder_rel.clone()) {
            clicked = Some(action);
        }
        // Rename and Delete are offered only for a folder the user made and
        // nothing has landed in. Once a tag is inside, the folder is
        // expressed by the container's own directory index, and moving it
        // means rewriting every tag beneath it — a container write, not a
        // workspace edit, and not what this menu does.
        if let Some(rel) = folder_rel.filter(|_| folder_is_pending_and_empty(node)) {
            if context_menu_button(ui, "Rename folder...").clicked() {
                clicked = Some(BrowserAction::RenameContainerFolder { rel: rel.clone() });
                close_menu(ui);
            }
            if context_menu_button(ui, "Delete folder").clicked() {
                clicked = Some(BrowserAction::DeleteContainerFolder { rel });
                close_menu(ui);
            }
        }
        context_menu_separator(ui);
    }

    // Loose folders receive this from the shared primary menu above;
    // indexed/cache folders have no Favorites context, but their browser
    // path is still useful on the clipboard.
    if !groups_mode && favorite_keys.is_none() {
        if context_menu_button(ui, "Copy Folder Path").clicked() {
            clicked = Some(BrowserAction::CopyFolderPath(node.rel_path.clone()));
            close_menu(ui);
        }
        context_menu_separator(ui);
    }

    // Counted for the label, every frame the menu is open; the keys are
    // gathered only on the click. Both come from the folder's whole scope,
    // the one Extract and the cache import act on, not a search's pruned node.
    let catalog = operation_entries(ui);
    let scope = FolderMenuScope::new(node, entries, catalog.as_deref().map(Vec::as_slice), groups_mode);
    let tag_count = scope.tag_count();
    if tag_count == 0 {
        ui.label(RichText::new("No tags in this folder").color(subtle_dark()));
    } else if context_menu_button(ui, &format!("Dump folder to JSON... ({tag_count})"))
        .clicked()
    {
        clicked = Some(BrowserAction::DumpLoadedFolderJson(scope.tag_keys()));
        close_menu(ui);
    }

    // Monolithic caches only. The tags in one are big-endian and read-only,
    // so the way out of a cache is a conversion into a kit rather than a copy
    // — and the destination is the kit's tags root, because a cache tag has
    // to land at its own path for every reference to it to resolve.
    if !groups_mode {
        let cache_tags = scope.cache_tag_count();
        if cache_tags > 0
            && context_menu_button(ui, &format!("Import into editing kit... ({cache_tags})"))
                .on_hover_text(
                    "Convert this folder to little-endian tags in an open editing kit, \
                     at the same paths, pulling in whatever they reference",
                )
                .clicked()
        {
            clicked = Some(BrowserAction::ImportCacheFolderIntoKit {
                prefix: folder_display_path(node),
            });
            close_menu(ui);
        }
    }

    // A group node is not a real folder, so only Folders mode may offer a
    // raw container-folder extraction. Type-specific bulk exports remain
    // valid in either view, matching their previous availability.
    if (groups_mode || favorite_keys.is_none())
        && let Some(action) =
            folder_extract_menu_button(ui, node, entries, is_container && !groups_mode, groups_mode)
    {
        clicked = Some(action);
    }
    clicked
}

/// The tags one folder row's menu counts and acts on.
///
/// A search draws a pruned tree, so its node holds only the matching tags,
/// while Extract on a loose source and the cache import act on every tag
/// under the folder's path. Counting the node made one menu offer
/// "Dump folder... (3)" beside "Extract Bitmaps... (40)", and an import
/// labelled (3) opened for hundreds. In Folders mode every item therefore
/// takes the kit's whole catalogue beneath the folder's path, the scope the
/// actions themselves use. Groups mode keeps the node: its path is a group
/// label, not a folder.
pub(super) struct FolderMenuScope<'a> {
    node: &'a TagTreeNode,
    entries: &'a [TagEntry],
    /// The kit's catalogue and the folder split for matching against it,
    /// when the menu counts by path.
    catalog: Option<(&'a [TagEntry], Vec<String>)>,
}

impl<'a> FolderMenuScope<'a> {
    pub(super) fn new(
        node: &'a TagTreeNode,
        entries: &'a [TagEntry],
        catalog: Option<&'a [TagEntry]>,
        groups_mode: bool,
    ) -> Self {
        let catalog = catalog
            .filter(|_| !groups_mode)
            .map(|catalog| (catalog, crate::core::source::folder_prefix(&node.rel_path)));
        Self { node, entries, catalog }
    }

    fn beneath(&self) -> Option<impl Iterator<Item = &'a TagEntry> + '_> {
        self.catalog.as_ref().map(|(catalog, prefix)| {
            let catalog: &'a [TagEntry] = catalog;
            catalog
                .iter()
                .filter(move |entry| crate::core::source::entry_beneath_prefix(entry, prefix))
        })
    }

    pub(super) fn tag_count(&self) -> usize {
        match self.beneath() {
            Some(entries) => entries.count(),
            None => count_tag_keys(self.node, self.entries),
        }
    }

    pub(super) fn tag_keys(&self) -> Vec<String> {
        match self.beneath() {
            Some(entries) => entries.map(|entry| entry.key.clone()).collect(),
            None => collect_tag_keys(self.node, self.entries),
        }
    }

    /// Counted with the predicate the import dialog filters by, on the
    /// prefix the menu sends, so the label is the number the dialog opens with.
    pub(super) fn cache_tag_count(&self) -> usize {
        match &self.catalog {
            Some((catalog, _)) => {
                let prefix = folder_display_path(self.node);
                catalog
                    .iter()
                    .filter(|entry| crate::app::import::conversion::cache_entry_is_under(entry, &prefix))
                    .count()
            }
            None => count_cache_tags(self.node, self.entries),
        }
    }
}

/// Whether two paths name the same place without case: component by
/// component, so a separator spelled either way on Windows still matches.
pub(in crate::app) fn paths_match_case_insensitive(a: &Path, b: &Path) -> bool {
    a.components().count() == b.components().count()
        && a.components()
            .zip(b.components())
            .all(|(a, b)| a.as_os_str().eq_ignore_ascii_case(b.as_os_str()))
}

/// Browser-only presentation hint. The extractor verifies this precisely by
/// resolving permutations against `sfx.fsb`; the conventional dialogue tree
/// lets menus avoid offering redundant language actions before a tag is read.
pub(super) fn sound_may_have_languages(display_path: &str) -> bool {
    display_path.to_ascii_lowercase().contains(r"sound\dialog\")
}

/// Collect the folder-wide export commands beneath one row. Keeping this
/// shared between the lazy loose-folder tree and fully indexed sources makes
/// menus share complete descendant counts and support raw container extraction.
pub(super) fn folder_extract_menu_button(
    ui: &mut Ui,
    node: &TagTreeNode,
    entries: &[TagEntry],
    include_container_tags: bool,
    groups_mode: bool,
) -> Option<BrowserAction> {
    let label = folder_display_path(node);
    // A group node holds its own entries, from a group tree built for the
    // view that draws it (a folder tab's beneath the tab's folder) and from
    // the complete index Groups view waits for. Matched by group over the
    // kit-wide catalogue instead, a folder tab's group counted and extracted
    // the whole kit's tags of that type.
    if browser_loose_source(ui) && !groups_mode {
        let catalog = operation_entries(ui);
        let entries = catalog.as_deref().map(Vec::as_slice).unwrap_or(entries);
        // A loose source has one canonical loaded-entry list shared by the sidebar,
        // favorites, and every folder pane. Filter that list by path instead of trusting
        // whichever lazy tree happens to be drawing this menu, otherwise the same folder
        // reports different counts in different views.
        let scan = ExtractScan {
            entries,
            folder: &node.rel_path,
            group: None,
            include_container_tags,
        };
        folder_extract_menu(ui, &label, include_container_tags, false, || {
            Extractables::Scan(scan)
        })
    } else {
        folder_extract_menu(ui, &label, include_container_tags, false, || {
            Extractables::Collected {
                entries,
                keys: collect_node_extractable_keys(node, entries, include_container_tags),
            }
        })
    }
}

/// Root-tree counterpart used by a folder tab header. A [`TagTree`] has the
/// same entry/child shape as a folder node but deliberately carries no label,
/// so the pane supplies the path used by raw-container extraction.
pub(in crate::app) fn folder_tree_extract_menu_button(
    ui: &mut Ui,
    tree: &TagTree,
    entries: &[TagEntry],
    label: &str,
    rel_path: &Path,
    include_container_tags: bool,
    open_left: bool,
) -> Option<BrowserAction> {
    let catalog = operation_entries(ui);
    let entries = if browser_loose_source(ui) {
        catalog.as_deref().map(Vec::as_slice).unwrap_or(entries)
    } else {
        entries
    };
    if browser_loose_source(ui) {
        let scan = ExtractScan {
            entries,
            folder: rel_path,
            group: None,
            include_container_tags,
        };
        folder_extract_menu(ui, label, include_container_tags, open_left, || {
            Extractables::Scan(scan)
        })
    } else {
        folder_extract_menu(ui, label, include_container_tags, open_left, || {
            Extractables::Collected {
                entries,
                keys: collect_tree_extractable_keys(tree, entries, include_container_tags),
            }
        })
    }
}

/// Which of the Extract submenu's items a click picked -- the only moment its keys are
/// wanted, because the submenu lists counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ExtractKind {
    ContainerTags,
    Bitmaps,
    Sounds,
    MaterialShaders,
    HlslIncludes,
}

/// Which Extract items one entry belongs to: a bit per kind, so the counting pass and the
/// click pass ask the same question and cannot drift apart.
const EXTRACT_CONTAINER: u8 = 1 << 0;
const EXTRACT_BITMAP: u8 = 1 << 1;
const EXTRACT_SOUND: u8 = 1 << 2;
const EXTRACT_SHADER: u8 = 1 << 3;
const EXTRACT_HLSL: u8 = 1 << 4;

fn extractable_mask(entry: &TagEntry, include_container_tags: bool) -> u8 {
    let mut mask = 0;
    if include_container_tags && matches!(entry.location, TagEntryLocation::Container { .. }) {
        mask |= EXTRACT_CONTAINER;
    }
    if is_bitmap_tag(entry) {
        mask |= EXTRACT_BITMAP;
    }
    if crate::app::editor::is_sound_group(entry.group_tag) {
        mask |= EXTRACT_SOUND;
    }
    if crate::app::editor::is_material_shader_tag(entry) {
        mask |= EXTRACT_SHADER;
    }
    if is_hlsl_include_tag(entry) {
        mask |= EXTRACT_HLSL;
    }
    mask
}

impl ExtractKind {
    /// In the order the submenu lists its items.
    pub(super) const ALL: [ExtractKind; 5] = [
        Self::ContainerTags,
        Self::Bitmaps,
        Self::Sounds,
        Self::MaterialShaders,
        Self::HlslIncludes,
    ];

    fn bit(self) -> u8 {
        match self {
            Self::ContainerTags => EXTRACT_CONTAINER,
            Self::Bitmaps => EXTRACT_BITMAP,
            Self::Sounds => EXTRACT_SOUND,
            Self::MaterialShaders => EXTRACT_SHADER,
            Self::HlslIncludes => EXTRACT_HLSL,
        }
    }
}

/// Container, bitmap, sound, material shader and HLSL include keys, in that order.
#[cfg(test)]
pub(super) type ExtractKeyLists = (Vec<String>, Vec<String>, Vec<String>, Vec<String>, Vec<String>);

/// Every Extract item's keys for a loose source in one call, as they used to arrive from a
/// single collector. Production code never wants all five: the submenu shows counts and a
/// click ships one kind, so `ExtractScan::keys` answers that alone and `ExtractScan::counts`
/// builds none. Tests of *membership* keep the one-call shape.
#[cfg(test)]
pub(super) fn collect_loaded_extractable_keys(
    entries: &[TagEntry],
    folder: &Path,
    include_container_tags: bool,
) -> ExtractKeyLists {
    let keys = ExtractScan {
        entries,
        folder,
        group: None,
        include_container_tags,
    }
    .all_keys();
    (
        keys.container,
        keys.bitmap,
        keys.sound,
        keys.material_shader,
        keys.hlsl_include,
    )
}

/// What the Extract submenu lists: how many tags of each kind the folder can ship, plus the
/// two facts about its sounds that the sound items' labels read.
pub(super) struct ExtractCounts {
    pub(super) container: usize,
    pub(super) bitmap: usize,
    pub(super) sound: usize,
    pub(super) material_shader: usize,
    pub(super) hlsl_include: usize,
    /// A sound below the folder whose dialogue tree may have per-language files.
    pub(super) localized_sounds: bool,
    /// A sound below the folder that does not: shared SFX.
    pub(super) shared_sounds: bool,
}

impl ExtractCounts {
    fn none() -> Self {
        Self {
            container: 0,
            bitmap: 0,
            sound: 0,
            material_shader: 0,
            hlsl_include: 0,
            localized_sounds: false,
            shared_sounds: false,
        }
    }

    fn is_empty(&self) -> bool {
        self.container == 0
            && self.bitmap == 0
            && self.sound == 0
            && self.material_shader == 0
            && self.hlsl_include == 0
    }

    fn add(&mut self, kind: ExtractKind) {
        match kind {
            ExtractKind::ContainerTags => self.container += 1,
            ExtractKind::Bitmaps => self.bitmap += 1,
            ExtractKind::Sounds => self.sound += 1,
            ExtractKind::MaterialShaders => self.material_shader += 1,
            ExtractKind::HlslIncludes => self.hlsl_include += 1,
        }
    }
}

/// The five key lists, for the paths that collect them up front.
#[derive(Clone, Default)]
pub(super) struct ExtractableKeys {
    pub(super) container: Vec<String>,
    pub(super) bitmap: Vec<String>,
    pub(super) sound: Vec<String>,
    pub(super) material_shader: Vec<String>,
    pub(super) hlsl_include: Vec<String>,
}

impl ExtractableKeys {
    fn push(&mut self, kind: ExtractKind, key: String) {
        match kind {
            ExtractKind::ContainerTags => self.container.push(key),
            ExtractKind::Bitmaps => self.bitmap.push(key),
            ExtractKind::Sounds => self.sound.push(key),
            ExtractKind::MaterialShaders => self.material_shader.push(key),
            ExtractKind::HlslIncludes => self.hlsl_include.push(key),
        }
    }

    pub(super) fn counts(&self) -> ExtractCounts {
        ExtractCounts {
            container: self.container.len(),
            bitmap: self.bitmap.len(),
            sound: self.sound.len(),
            material_shader: self.material_shader.len(),
            hlsl_include: self.hlsl_include.len(),
            ..ExtractCounts::none()
        }
    }

    fn take(&mut self, kind: ExtractKind) -> Vec<String> {
        match kind {
            ExtractKind::ContainerTags => std::mem::take(&mut self.container),
            ExtractKind::Bitmaps => std::mem::take(&mut self.bitmap),
            ExtractKind::Sounds => std::mem::take(&mut self.sound),
            ExtractKind::MaterialShaders => std::mem::take(&mut self.material_shader),
            ExtractKind::HlslIncludes => std::mem::take(&mut self.hlsl_include),
        }
    }
}

/// A loose source's Extract submenu: the whole loaded catalogue, filtered by folder -- or by
/// group, in Groups mode. The path is split once per pass, and a keyword's key is built for
/// nothing at all: an entry's membership is tested in place.
pub(super) struct ExtractScan<'a> {
    pub(super) entries: &'a [TagEntry],
    pub(super) folder: &'a Path,
    /// Groups mode: the node's type label, matched per entry instead of as a path.
    pub(super) group: Option<&'a str>,
    pub(super) include_container_tags: bool,
}

impl<'a> ExtractScan<'a> {
    fn beneath(&self, entry: &TagEntry, prefix: &[String]) -> bool {
        match self.group {
            // The label is what the node was filed under, so comparing it without building
            // it is the difference between one pass over the catalogue and one `String` per
            // entry per frame (the audit's WP04c-01).
            Some(label) => crate::core::source::entry_in_group_label(entry, label),
            None => crate::core::source::entry_beneath_prefix(entry, prefix),
        }
    }

    /// One pass over the entries this scan holds, each with the kinds it belongs to: shared
    /// by the counting and the collecting forms so they cannot drift apart.
    fn for_each(&self, mut visit: impl FnMut(&TagEntry, u8)) {
        // The folder is one path however many entries it holds, and the submenu asks this
        // per frame it is open: splitting it per entry was a `String` and a `Vec` each.
        let prefix = crate::core::source::folder_prefix(self.folder);
        for entry in self.entries.iter().filter(|entry| self.beneath(entry, &prefix)) {
            visit(entry, extractable_mask(entry, self.include_container_tags));
        }
    }

    /// One pass, no keys: the submenu draws its labels from the counts.
    pub(super) fn counts(&self) -> ExtractCounts {
        let mut counts = ExtractCounts::none();
        self.for_each(|entry, mask| {
            for kind in ExtractKind::ALL {
                if mask & kind.bit() == 0 {
                    continue;
                }
                counts.add(kind);
                if kind == ExtractKind::Sounds {
                    if sound_may_have_languages(&entry.display_path) {
                        counts.localized_sounds = true;
                    } else {
                        counts.shared_sounds = true;
                    }
                }
            }
        });
        counts
    }

    /// The keys of one kind, for the item that was clicked.
    pub(super) fn keys(&self, kind: ExtractKind) -> Vec<String> {
        let mut keys = Vec::new();
        self.for_each(|entry, mask| {
            if mask & kind.bit() != 0 {
                keys.push(extract_key(entry));
            }
        });
        keys
    }

    /// Every kind's keys in one pass, for the tests that check which entry landed in which
    /// list: production asks for the clicked kind alone.
    #[cfg(test)]
    pub(super) fn all_keys(&self) -> ExtractableKeys {
        let mut keys = ExtractableKeys::default();
        self.for_each(|entry, mask| {
            for kind in ExtractKind::ALL {
                if mask & kind.bit() != 0 {
                    keys.push(kind, extract_key(entry));
                }
            }
        });
        keys
    }
}

/// Where an Extract submenu gets what it shows.
pub(super) enum Extractables<'a> {
    /// A loose source: filter the shared catalogue. Counting is per frame the submenu is
    /// open, so it builds no keys; the keys for whichever one item is clicked are collected
    /// then. Before this, opening a folder's context menu on a loose source cloned every
    /// matching key out of the whole catalogue -- and in Groups mode cloned every whole
    /// entry into a list first -- on every frame it stayed open.
    Scan(ExtractScan<'a>),
    /// Keys collected up front, from a container tree's node or from a selection.
    Collected {
        entries: &'a [TagEntry],
        keys: ExtractableKeys,
    },
}

impl<'a> Extractables<'a> {
    pub(super) fn counts(&self) -> ExtractCounts {
        match self {
            Self::Scan(scan) => scan.counts(),
            Self::Collected { entries, keys } => {
                let mut counts = keys.counts();
                let collected: HashSet<&str> = keys.sound.iter().map(String::as_str).collect();
                for entry in entries.iter().filter(|e| collected.contains(e.key.as_str())) {
                    if sound_may_have_languages(&entry.display_path) {
                        counts.localized_sounds = true;
                    } else {
                        counts.shared_sounds = true;
                    }
                }
                counts
            }
        }
    }

    pub(super) fn keys(&mut self, kind: ExtractKind) -> Vec<String> {
        match self {
            Self::Scan(scan) => scan.keys(kind),
            Self::Collected { keys, .. } => keys.take(kind),
        }
    }
}

/// The Extract submenu itself. `source` is built, and so the folder is scanned, only while
/// the submenu draws: egui runs a submenu's contents when it is open and nothing otherwise,
/// so right-clicking a folder no longer walks the catalogue at all -- previously that scan
/// ran on every frame the *folder's* menu was open, whether or not Extract was ever reached.
fn folder_extract_menu<'a>(
    ui: &mut Ui,
    label: &str,
    include_container_tags: bool,
    open_left: bool,
    source: impl FnOnce() -> Extractables<'a>,
) -> Option<BrowserAction> {
    let contents = |ui: &mut Ui| {
        let mut source = source();
        let counts = source.counts();
        folder_extract_contents(ui, &mut source, &counts, label, include_container_tags)
    };
    if open_left {
        left_opening_context_menu_submenu_button(ui, "Extract", ButtonIcon::Export, contents)
    } else {
        context_menu_submenu_button(ui, "Extract", ButtonIcon::Export, contents)
    }
}

pub(in crate::app::browser) fn folder_extract_menu_from_keys(
    ui: &mut Ui,
    entries: &[TagEntry],
    label: &str,
    container_keys: Vec<String>,
    bitmap_keys: Vec<String>,
    sound_keys: Vec<String>,
    material_shader_keys: Vec<String>,
    hlsl_include_keys: Vec<String>,
    include_container_tags: bool,
    open_left: bool,
) -> Option<BrowserAction> {
    let keys = ExtractableKeys {
        container: container_keys,
        bitmap: bitmap_keys,
        sound: sound_keys,
        material_shader: material_shader_keys,
        hlsl_include: hlsl_include_keys,
    };
    folder_extract_menu(ui, label, include_container_tags, open_left, move || {
        Extractables::Collected { entries, keys }
    })
}

/// The keys of every Extract item for one lazy tree node and its descendants.
fn collect_node_extractable_keys(
    node: &TagTreeNode,
    entries: &[TagEntry],
    include_container_tags: bool,
) -> ExtractableKeys {
    ExtractableKeys {
        container: if include_container_tags { collect_container_tag_keys(node, entries) } else { Default::default() },
        bitmap: collect_bitmap_keys(node, entries),
        sound: collect_sound_keys(node, entries),
        material_shader: collect_material_shader_keys(node, entries),
        hlsl_include: collect_hlsl_include_keys(node, entries),
    }
}

/// [`collect_node_extractable_keys`]' counterpart for a root tree, which holds entry indices
/// rather than a folder path.
fn collect_tree_extractable_keys(
    tree: &TagTree,
    entries: &[TagEntry],
    include_container_tags: bool,
) -> ExtractableKeys {
    let mut keys = ExtractableKeys::default();
    for &entry_index in &tree.entries {
        let Some(entry) = entries.get(entry_index) else {
            continue;
        };
        let mask = extractable_mask(entry, include_container_tags);
        for kind in ExtractKind::ALL {
            if mask & kind.bit() != 0 {
                keys.push(kind, extract_key(entry));
            }
        }
    }
    for child in &tree.children {
        if include_container_tags {
            collect_container_tag_keys_into(child, entries, &mut keys.container);
        }
        collect_bitmap_keys_into(child, entries, &mut keys.bitmap);
        collect_sound_keys_into(child, entries, &mut keys.sound);
        collect_material_shader_keys_into(child, entries, &mut keys.material_shader);
        collect_hlsl_include_keys_into(child, entries, &mut keys.hlsl_include);
    }
    keys
}

// How many keys the Extract paths cloned, per thread, under `cfg(test)` only: the submenu
// shows counts, so the answer while a menu is merely open has to be zero (the audit's
// WP04c-01).
#[cfg(test)]
thread_local! {
    static EXTRACT_KEY_CLONES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(in crate::app) fn extract_key_clones() -> usize {
    EXTRACT_KEY_CLONES.with(std::cell::Cell::get)
}

/// Counted only under `cfg(test)`; a release build pays nothing for the measurement.
fn extract_key(entry: &TagEntry) -> String {
    #[cfg(test)]
    EXTRACT_KEY_CLONES.with(|clones| clones.set(clones.get() + 1));
    entry.key.clone()
}

/// What the Extract submenu offers, in the order it offers it, with the counts the scan
/// produced. A click asks [`Extractables::keys`] for the kind it shipped.
pub(super) fn folder_extract_contents(
    ui: &mut Ui,
    source: &mut Extractables<'_>,
    counts: &ExtractCounts,
    label: &str,
    include_container_tags: bool,
) -> Option<BrowserAction> {
    style_tag_context_menu(ui);
    let mut action = None;
    if !extraction_catalog_complete(ui) {
        let scanning = browser_entries_scanning(ui);
        let response = ui
            .add_enabled_ui(!scanning, |ui| context_menu_button(ui, "Load Folder"))
            .inner
            .on_hover_text("Load the workspace tag list so Extract includes every tag beneath the selected folders, including unopened subfolders. This does not open editor tabs.");
        if response.clicked() {
            action = Some(BrowserAction::LoadFolderExtractables {
                rel_path: PathBuf::new(),
                label: "Tags".into(),
            });
            close_menu(ui);
        }
        if scanning {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Loading...");
            });
        }
        return action;
    }
    if counts.is_empty() {
        ui.label(RichText::new("No Extractable Tags").color(subtle_dark()));
        return None;
    }
    if include_container_tags && counts.container > 0 {
        let count = counts.container;
        let response = ui
            .add_enabled_ui(count > 0, |ui| {
                context_menu_button(ui, &format!("Extract Tags to Folder... ({count})"))
            })
            .inner
            .on_hover_text(
                "Write every tag this folder ships to a folder on disk, laid out like an \
         editing kit",
            );
        if response.clicked() {
            action = Some(BrowserAction::ExtractContainerFolderTags {
                label: label.to_owned(),
                keys: source.keys(ExtractKind::ContainerTags),
            });
            close_menu(ui);
        }
    }

    let bitmap_count = counts.bitmap;
    if bitmap_count > 0 {
        let bitmap_response = ui
            .add_enabled_ui(bitmap_count > 0, |ui| {
                context_menu_button(ui, &format!("Extract Bitmaps... ({bitmap_count})"))
            })
            .inner;
        if bitmap_response.clicked() {
            action = Some(BrowserAction::ExtractBitmapFolder(
                source.keys(ExtractKind::Bitmaps),
            ));
            close_menu(ui);
        }
        if browser_game_keeps_bitmap_sources(ui) {
            let source_response = ui
                .add_enabled_ui(bitmap_count > 0, |ui| {
                    context_menu_button(ui, &format!("Extract Bitmap Sources... ({bitmap_count})"))
                })
                .inner
                .on_hover_text(BITMAP_SOURCE_HOVER);
            if source_response.clicked() {
                action = Some(BrowserAction::ExtractBitmapSourceFolder(
                    source.keys(ExtractKind::Bitmaps),
                ));
                close_menu(ui);
            }
        }
    }
    let sound_count = counts.sound;
    if sound_count > 0 {
        let language = browser_sound_language(ui);
        // The scan that counted the sounds answered these two on the way past, which is what
        // used to be done by building a set of the sound keys and looking each one's entry
        // up again from the catalogue.
        let has_localized_sounds = counts.localized_sounds;
        let has_shared_sounds = counts.shared_sounds;
        let selected_label = if has_localized_sounds {
            format!("Extract Sounds ({language}) ({sound_count})")
        } else {
            format!("Extract Sounds ({sound_count})")
        };
        let sound_response = ui
            .add_enabled_ui(sound_count > 0, |ui| {
                context_menu_button(ui, &selected_label)
            })
            .inner
            .on_hover_text(format!(
                "Extract {} from {sound_count} sound tag(s){}",
                if has_localized_sounds {
                    format!("the last-selected language ({language})")
                } else {
                    "shared audio".to_owned()
                },
                if has_localized_sounds && has_shared_sounds {
                    "; shared SFX are extracted once"
                } else {
                    ""
                }
            ));
        if sound_response.clicked() {
            action = Some(BrowserAction::ExtractSound {
                keys: source.keys(ExtractKind::Sounds),
                all_languages: false,
            });
            close_menu(ui);
        }
        let available_languages = browser_sound_available_languages(ui);
        let language_suffix =
            available_languages.map_or_else(String::new, |count| format!(" ×{count}"));
        // Shared SFX have no meaningful language fan-out.
        if has_localized_sounds {
            let all_sound_response = ui
        .add_enabled_ui(
            sound_count > 0 && available_languages != Some(0),
            |ui| {
                context_menu_button(
                    ui,
                    &format!(
                        "Extract Sounds (All Available Languages) ({sound_count}){language_suffix}"
                    ),
                )
            },
        )
        .inner
        .on_hover_text(
            "Extract every installed language from localized tags; shared SFX are extracted once",
        );
            if all_sound_response.clicked() {
                action = Some(BrowserAction::ExtractSound {
                    keys: source.keys(ExtractKind::Sounds),
                    all_languages: true,
                });
                close_menu(ui);
            }
        }
    }
    let shader_count = counts.material_shader;
    if shader_count > 0 {
        let shader_response = ui
            .add_enabled_ui(shader_count > 0, |ui| {
                context_menu_button(
                    ui,
                    &format!("Extract Material Shader Sources... ({shader_count})"),
                )
            })
            .inner;
        if shader_response.clicked() {
            action = Some(BrowserAction::ExtractMaterialShaderSourceFolder(
                source.keys(ExtractKind::MaterialShaders),
            ));
            close_menu(ui);
        }
    }
    let hlsl_count = counts.hlsl_include;
    if hlsl_count > 0 {
        let hlsl_response = ui
            .add_enabled_ui(hlsl_count > 0, |ui| {
                context_menu_button(ui, &format!("Extract HLSL Includes... ({hlsl_count})"))
            })
            .inner;
        if hlsl_response.clicked() {
            action = Some(BrowserAction::ExtractHlslIncludeFolder(
                source.keys(ExtractKind::HlslIncludes),
            ));
            close_menu(ui);
        }
    }
    action
}

/// The leading actions shared by loose folders wherever they appear. Keeping
/// this sequence in one place prevents Favorites, the sidebar, and folder tabs
/// from silently losing different commands as the menu evolves.
pub(in crate::app) fn loose_folder_primary_menu_items(
    ui: &mut Ui,
    rel_path: &Path,
    label: &str,
    favorited: Option<bool>,
    open_in_new_tab: bool,
    extract: impl FnOnce(&mut Ui) -> Option<BrowserAction>,
) -> Option<BrowserAction> {
    let mut action = loose_folder_transfer_menu_items(ui, rel_path, label);
    if let Some(favorited) = favorited
        && context_menu_button(
            ui,
            if favorited {
                "Remove from Favorites"
            } else {
                "Add to Favorites"
            },
        )
        .clicked()
        {
            action = Some(BrowserAction::ToggleFolderFavorite(rel_path.to_path_buf()));
            close_menu(ui);
        }
    if open_in_new_tab
        && context_menu_button(ui, "Open in new tab").clicked() {
            action = Some(BrowserAction::OpenFolderBrowser {
                rel_path: rel_path.to_path_buf(),
                label: label.to_owned(),
                open_in_new_tab: true,
            });
            close_menu(ui);
        }
    if favorited.is_some() || open_in_new_tab {
        context_menu_separator(ui);
    }
    if let Some(import) = loose_folder_import_menu_item(ui, rel_path) {
        action = Some(import);
    }
    if let Some(extract) = extract(ui) {
        action = Some(extract);
    }
    context_menu_separator(ui);
    action
}

/// The folder opener and Copy Folder Path, shared by every loose-folder menu.
/// The opener is the action the tag menu offers, aimed at the folder: a
/// browser folder maps straight onto a directory under the tags root, so
/// there is nothing to resolve beyond joining the two. `tags_root` binds it
/// to the root the row was drawn from, when the row knows it.
pub(super) fn loose_folder_location_menu_items(
    ui: &mut Ui,
    rel_path: &Path,
    tags_root: Option<&Path>,
) -> Option<BrowserAction> {
    let mut action = None;
    if context_menu_button(ui, crate::app::browser::actions::folder_opener_label()).clicked() {
        action = Some(BrowserAction::OpenLooseFolderInExplorer {
            rel_path: tags_root.map_or_else(|| rel_path.to_path_buf(), |root| root.join(rel_path)),
        });
        close_menu(ui);
    }
    if context_menu_button(ui, "Copy Folder Path").clicked() {
        action = Some(BrowserAction::CopyFolderPath(rel_path.to_path_buf()));
        close_menu(ui);
    }
    action
}

/// The destination-changing actions shared by every loose-folder menu: the
/// sidebar, a docked folder browser, and that browser's header.
pub(in crate::app) fn loose_folder_transfer_menu_items(
    ui: &mut Ui,
    rel_path: &Path,
    label: &str,
) -> Option<BrowserAction> {
    const GAP: f32 = 4.0;
    let width = (ui.available_width() - GAP * 3.0) / 4.0;
    let enabled = !rel_path.as_os_str().is_empty();
    let mut action = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        if context_menu_primary_button(ui, "Rename", enabled, width)
            .on_hover_text("Rename this folder and update every reference to the tags inside it")
            .clicked()
        {
            action = Some(BrowserAction::RenameLooseFolder {
                rel_path: rel_path.to_path_buf(),
                label: label.to_owned(),
            });
        }
        if context_menu_primary_button(ui, "Move", enabled, width).clicked() {
            action = Some(BrowserAction::MoveLooseFolder {
                rel_path: rel_path.to_path_buf(),
                label: label.to_owned(),
            });
        }
        if context_menu_primary_button(ui, "Copy To", enabled, width).clicked() {
            action = Some(BrowserAction::CopyLooseFolder {
                rel_path: rel_path.to_path_buf(),
                label: label.to_owned(),
            });
        }
        if context_menu_primary_button(ui, "Delete", enabled, width)
            .on_hover_text("Delete this folder after reviewing its tags and outside references")
            .clicked()
        {
            action = Some(BrowserAction::DeleteLooseFolder { rel_path: rel_path.to_path_buf() });
        }
    });
    if action.is_some() {
        close_menu(ui);
    }
    context_menu_separator(ui);
    action
}

fn loose_folder_import_menu_item(ui: &mut Ui, rel_path: &Path) -> Option<BrowserAction> {
    // Import is intentionally not Expert-gated: bringing content in from
    // another kit is a primary folder operation and reviews before writing.
    if !rel_path.as_os_str().is_empty()
        && let Some(copy) = copy_to_another_kit_menu_item(ui, rel_path)
    {
        return Some(copy);
    }
    if context_menu_button(ui, "Port tags here...")
        .on_hover_text(
            "Bring in tags from another kit or a download: this game's are copied as they \
             are, and another game's are converted",
        )
        .clicked()
    {
        close_menu(ui);
        return Some(BrowserAction::ImportTagsIntoLooseFolder {
            rel_path: rel_path.to_path_buf(),
        });
    }
    None
}

/// Port to Another Kit, for a loose folder (`rel_path` in the tags folder)
/// or tag (its file).
pub(super) fn copy_to_another_kit_menu_item(ui: &mut Ui, rel_path: &Path) -> Option<BrowserAction> {
    if context_menu_button(ui, "Port to Another Kit...")
        .on_hover_text(
            "Copy this into another kit, converted if that kit is for another game, after \
             reviewing what it already has",
        )
        .clicked()
    {
        close_menu(ui);
        return Some(BrowserAction::CopyToAnotherKit {
            rel_path: rel_path.to_path_buf(),
        });
    }
    None
}

/// Colour for a folder row: marked when anything beneath it carries edits that
/// are not written into the game, so the workspace can be scanned top-down for
/// where the modifications actually are.
pub(super) fn folder_label_color(ui: &Ui, node: &TagTreeNode) -> Color32 {
    match browser_modified_tags(ui) {
        Some(modified) if modified.subtree_has_modified(node) => modified_text(),
        // A folder the user made that nothing has landed in yet is not in any
        // pak, so it is drawn as the intention it is rather than as content.
        _ if folder_is_pending_and_empty(node) => subtle_dark(),
        _ => text_dark(),
    }
}

/// The Campaign Evolved authoring items, shared by a folder's context menu and
/// by the browser's empty space.
///
/// `folder_rel` is `None` at the container root. Shared so the two cannot offer
/// different sets: the root gained these only after the fact, and a second copy
/// is how it would quietly fall behind again.
pub(in crate::app::browser) fn container_authoring_menu_items(
    ui: &mut Ui,
    folder_rel: Option<String>,
) -> Option<BrowserAction> {
    let mut clicked = None;
    if context_menu_button(ui, "New tag here...").clicked() {
        clicked = Some(BrowserAction::NewTagInFolder {
            folder_rel: folder_rel.clone(),
        });
        close_menu(ui);
    }
    if context_menu_button(ui, "Import tag here...").clicked() {
        clicked = Some(BrowserAction::ImportTagInFolder {
            folder_rel: folder_rel.clone(),
        });
        close_menu(ui);
    }
    if context_menu_button(ui, "New folder here...").clicked() {
        clicked = Some(BrowserAction::NewContainerFolder {
            parent_rel: folder_rel,
        });
        close_menu(ui);
    }
    clicked
}

/// Claim the browser's empty space below the tree so the container *root* can be
/// right-clicked.
///
/// Without this the root is unreachable. Every authoring menu hangs off a tree
/// node, and a real node's `rel_path` is never empty — so `folder_rel: None`,
/// which is the whole representation of "the container root", had no way to be
/// produced by any gesture.
pub(super) fn draw_container_root_target(ui: &mut Ui) -> Option<BrowserAction> {
    // Fills the empty area when the tree is short — the usual case, since
    // folders start collapsed — and stays a right-clickable strip under the last
    // row when the tree is long enough to have scrolled past the viewport.
    let size = Vec2::new(
        ui.available_width(),
        ui.available_size_before_wrap().y.max(24.0),
    );
    let (_, response) = ui.allocate_exact_size(size, Sense::click());
    let mut clicked = None;
    context_menu(&response, |ui| {
        style_tag_context_menu(ui);
        // Right-clicking blank space is ambiguous about what it acts on, so the
        // menu says.
        ui.label(RichText::new("Container root").color(subtle_dark()).small());
        context_menu_separator(ui);
        clicked = container_authoring_menu_items(ui, None);
    });
    clicked
}
