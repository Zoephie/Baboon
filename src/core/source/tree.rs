//! Tag trees, folder scanning, and entry discovery.

use crate::core::format::TagNameIndexExt as _;
use super::*;

/// Builds a path hierarchy whose stored indices address `entries` exactly.
pub fn build_tree(entries: &[TagEntry]) -> TagTree {
    build_tree_with_folders(entries, &[])
}

/// Build a folder tree rooted beneath `folder` while keeping indices pointed
/// at the original, full-path entries. Node paths remain source-relative so
/// opening a nested folder or invoking a folder action needs no rebasing.
pub fn build_tree_beneath(entries: &[TagEntry], folder: &Path) -> TagTree {
    let prefix = split_display_path(&path_to_display(folder));
    let mut root = TreeBuildNode::default();
    for (index, entry) in entries.iter().enumerate() {
        let parts = split_display_path(&entry.display_path);
        if !display_path_is_beneath(&parts, &prefix) {
            continue;
        }
        let beneath = &parts[prefix.len()..];
        if beneath.len() == 1 {
            root.entries.push(index);
            continue;
        }
        let mut node = &mut root;
        for part in &beneath[..beneath.len() - 1] {
            node = node.children.entry(part.clone()).or_default();
        }
        node.entries.push(index);
    }
    let parent: PathBuf = prefix.iter().collect();
    TagTree {
        children: finish_children(root.children, &parent),
        entries: root.entries,
    }
}

/// Build the initially visible portion of a loose folder tab without scanning
/// its descendants. Direct tags are indexed now; each child remains lazy and
/// is materialized only when the user expands it.
pub fn build_lazy_folder_tree_beneath(
    root: &Path,
    folder: &Path,
    entries: &mut Vec<TagEntry>,
    names: &TagNameIndex,
) -> Result<TagTree> {
    // A folder tab restored from the session comes back spelled with '/', and
    // joined to a Windows root as it is, its direct tags would be keyed
    // `…\objects/characters/brute\brute.shader` where the full scan writes
    // backslashes throughout: a refresh would then orphan an open one. Only
    // the relative part is respelled; the root keeps its saved spelling.
    let folder: PathBuf = folder.components().collect();
    let children = list_direct_child_nodes(root, &folder)?;
    let mut direct_entries = scan_folder_direct_entries(root, &root.join(&folder), names)?;
    direct_entries.sort_by_cached_key(|a| natural_key(&a.display_path));

    let mut indices = Vec::with_capacity(direct_entries.len());
    for entry in direct_entries {
        if let Some(index) = entries.iter().position(|known| known.key == entry.key) {
            indices.push(index);
        } else {
            indices.push(entries.len());
            entries.push(entry);
        }
    }
    Ok(TagTree {
        children,
        entries: indices,
    })
}

/// Build a group tree containing only entries beneath `folder`, while keeping
/// every stored index pointed at the original `entries` slice.
pub fn build_group_tree_beneath(entries: &[TagEntry], folder: &Path) -> TagTree {
    let prefix = split_display_path(&path_to_display(folder));
    build_group_tree_from_indices(
        entries,
        entries.iter().enumerate().filter_map(|(index, entry)| {
            display_path_is_beneath(&split_display_path(&entry.display_path), &prefix)
                .then_some(index)
        }),
    )
}

/// Whether an entry lives below `folder` rather than being the folder itself.
/// Paths are source-relative and compared case-insensitively to match Windows
/// editing-kit behavior.
pub fn entry_is_beneath_folder(entry: &TagEntry, folder: &Path) -> bool {
    display_path_is_beneath(
        &split_display_path(&entry.display_path),
        &folder_prefix(folder),
    )
}

/// A folder's display path, split into the segments `display_path_is_beneath` compares
/// against.
///
/// Split it once per scan. `entry_is_beneath_folder` has to answer it per entry, which is
/// a `String` plus a `Vec<String>` per entry for the *same* folder -- and the folder
/// context menu asks per entry, per frame it is open, over the whole loaded catalogue
/// (the audit's WP04c-01). [`entry_beneath_prefix`] is the loop form.
pub fn folder_prefix(folder: &Path) -> Vec<String> {
    note_folder_split();
    split_display_path(&path_to_display(folder))
}

/// Whether `entry` lies beneath a folder already split by [`folder_prefix`].
pub fn entry_beneath_prefix(entry: &TagEntry, prefix: &[String]) -> bool {
    display_path_is_beneath(&split_display_path(&entry.display_path), prefix)
}

// How many times a folder path was split for a containment test, per thread, under
// `cfg(test)` only: what the row asserts is that a scan splits its folder once, whatever
// the number of entries, so the count has to be visible.
#[cfg(test)]
thread_local! {
    static FOLDER_SPLITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn folder_splits() -> usize {
    FOLDER_SPLITS.with(std::cell::Cell::get)
}

/// Counted only under `cfg(test)`; a release build pays nothing for the measurement.
fn note_folder_split() {
    #[cfg(test)]
    FOLDER_SPLITS.with(|count| count.set(count.get() + 1));
}

fn display_path_is_beneath(parts: &[String], prefix: &[String]) -> bool {
    parts.len() > prefix.len()
        && parts[..prefix.len()]
            .iter()
            .zip(prefix)
            .all(|(part, expected)| part.eq_ignore_ascii_case(expected))
}

/// [`build_tree`], plus folders that exist only because the user asked for them.
///
/// A container folder has no independent existence on either side: this tree is
/// derived entirely from `display_path`, and a pak's directory index can only
/// encode a directory that has a file beneath it. So a folder made to organise
/// work into is carried here until the first tag lands in it, at which point the
/// container's own index starts expressing it and the seed becomes redundant
/// (re-seeding it is a no-op, so the row is kept rather than pruned).
///
/// `extra_folders` are tag paths matching `display_path` casing.
pub fn build_tree_with_folders(entries: &[TagEntry], extra_folders: &[String]) -> TagTree {
    let mut root = TreeBuildNode::default();
    for (index, entry) in entries.iter().enumerate() {
        let parts = split_display_path(&entry.display_path);
        if parts.len() <= 1 {
            root.entries.push(index);
            continue;
        }

        let mut node = &mut root;
        for part in &parts[..parts.len() - 1] {
            node = node.children.entry(part.clone()).or_default();
        }
        node.entries.push(index);
    }

    // Seeded after the entries so `pending` marks only the nodes no tag reached.
    // A folder that already exists keeps its derived identity untouched.
    for folder in extra_folders {
        let mut node = &mut root;
        for part in split_display_path(folder) {
            let fresh = !node.children.contains_key(&part);
            node = node.children.entry(part).or_default();
            node.pending |= fresh;
        }
    }

    TagTree {
        children: finish_children(root.children, Path::new("")),
        entries: root.entries,
    }
}

/// Rebuilds a mounted source's folder tree, re-applying the workspace's pending
/// folders.
///
/// Every site that reassigns `source.tree` for a *live* kit must go through
/// this. A bare [`build_tree`] there is not wrong so much as forgetful: it
/// silently drops every folder the user made and has not filled yet, and it does
/// so on unrelated events like a delete or a duplicate.
pub fn rebuild_folder_tree(source: &mut LoadedSourceData, pending_folders: &[String]) {
    source.tree = build_tree_with_folders(&source.entries, pending_folders);
}

/// Groups entries by friendly tag group while preserving entry-vector indices.
pub fn build_group_tree(entries: &[TagEntry]) -> TagTree {
    build_group_tree_from_indices(entries, 0..entries.len())
}

fn build_group_tree_from_indices(
    entries: &[TagEntry],
    indices: impl IntoIterator<Item = usize>,
) -> TagTree {
    let mut root = TreeBuildNode::default();
    for index in indices {
        let label = group_tree_label(&entries[index]);
        root.children.entry(label).or_default().entries.push(index);
    }
    TagTree {
        children: finish_children(root.children, Path::new("")),
        entries: root.entries,
    }
}

// How many whole group labels were built, per thread, under `cfg(test)` only: the
// Groups-mode Extract menu compares a label per catalogue entry, per frame its menu is
// open, and comparing without building is what that counter is for (the audit's WP04c-01).
#[cfg(test)]
thread_local! {
    static GROUP_LABEL_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn group_label_builds() -> usize {
    GROUP_LABEL_BUILDS.with(std::cell::Cell::get)
}

/// Counted only under `cfg(test)`; a release build pays nothing for the measurement.
fn note_group_label_build() {
    #[cfg(test)]
    GROUP_LABEL_BUILDS.with(|builds| builds.set(builds.get() + 1));
}

/// The Groups-view node an entry is filed under, e.g. `bitmap bitm`.
///
/// This builds two or three `String`s. A caller that only wants to know whether an entry is
/// filed under a given label should use [`entry_in_group_label`] instead.
pub fn group_tree_label(entry: &TagEntry) -> String {
    note_group_label_build();
    let fourcc = format_group_tag(entry.group_tag);
    let group = friendly_group_name(entry.group_tag, entry.group_name.as_deref(), &fourcc);
    if group == fourcc {
        fourcc
    } else {
        format!("{group} {fourcc}")
    }
}

/// Whether [`group_tree_label`] would say `label` for this entry, without building the
/// label: the same cascade the tree used to file the entry follows -- the tag's own name
/// unless it only restates the fourcc, then the engine's table, then the fourcc itself --
/// and compares the pieces against `label` instead of formatting them into a `String` per
/// entry. That per-entry `String` was the Groups-mode Extract menu's cost: the whole
/// catalogue, every frame the menu stayed open (the audit's WP04c-01).
///
/// Equal to `group_tree_label(entry) == label`, including for a group name that differs
/// from its fourcc only in letter case (which the engine's own name for the group replaces,
/// because `friendly_group_name` skips it) and for a fourcc that is not valid UTF-8 (which
/// `format_group_tag` turns into replacement characters, and which is answered by asking it).
pub fn entry_in_group_label(entry: &TagEntry, label: &str) -> bool {
    let bytes = entry.group_tag.to_be_bytes();
    let trimmed = bytes.len()
        - bytes
            .iter()
            .rev()
            .take_while(|byte| **byte == b'\0' || **byte == b' ')
            .count();
    let Ok(fourcc) = std::str::from_utf8(&bytes[..trimmed]) else {
        return group_tree_label(entry) == label;
    };
    let name = match entry.group_name.as_deref() {
        Some(indexed) if !indexed.eq_ignore_ascii_case(fourcc) => indexed,
        _ => fallback_group_name(entry.group_tag).unwrap_or(fourcc),
    };
    if name == fourcc {
        return label == fourcc;
    }
    // The two-word form, compared by length and byte ranges so nothing is formatted:
    // `label` must be `name`, a space, then `fourcc`, with nothing left over.
    let label = label.as_bytes();
    label.len() == name.len() + 1 + fourcc.len()
        && label.starts_with(name.as_bytes())
        && label[name.len()] == b' '
        && &label[name.len() + 1..] == fourcc.as_bytes()
}

fn friendly_group_name(group_tag: u32, indexed_name: Option<&str>, fourcc: &str) -> String {
    match indexed_name {
        Some(name) if !name.eq_ignore_ascii_case(fourcc) => return name.to_owned(),
        _ => {}
    }
    fallback_group_name(group_tag)
        .map(str::to_owned)
        .unwrap_or_else(|| fourcc.to_owned())
}

/// A group's name when the tag's own index has none: the engine's table,
/// generated from every MCC title's definitions.
///
/// A hand-kept table used to follow it here, but every group in it is also
/// in the engine's, so it could never answer; six of its names were wrong
/// besides (`pman` as `particle_model`, `snde` as `sound_effect_template`).
fn fallback_group_name(group_tag: u32) -> Option<&'static str> {
    group_tag_to_extension(group_tag)
}

/// Materializes one lazy folder node exactly once and appends its direct tags.
/// Existing entry indices remain valid because new entries are append-only.
pub fn load_folder_node_entries(
    root: &Path,
    node: &mut TagTreeNode,
    entries: &mut Vec<TagEntry>,
    names: &TagNameIndex,
) -> Result<()> {
    // A folder path restored from a session is spelled with '/', but file keys
    // must keep the full scan's spelling. Normalize only the relative part,
    // preserving the saved root.
    node.rel_path = node.rel_path.components().collect();
    if !node.children_loaded {
        node.children = list_direct_child_nodes(root, &node.rel_path)?;
        node.children_loaded = true;
    }
    if node.entries_loaded {
        return Ok(());
    }
    let folder = root.join(&node.rel_path);
    let mut found = scan_folder_direct_entries(root, &folder, names)?;
    found.sort_by_cached_key(|entry| natural_key(&entry.display_path));
    // A tag already in the list (loaded before the tree was rebuilt, or added
    // by a save or a new tag) keeps its slot. Appending it again, as this
    // used to, left the same key in the list twice after every Save As or New
    // Tag followed by re-expanding its folder.
    let known: HashMap<&str, usize> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| (entry.key.as_str(), index))
        .collect();
    let mut indices = Vec::with_capacity(found.len());
    let mut appended = Vec::new();
    for entry in found {
        match known.get(entry.key.as_str()) {
            Some(&index) => indices.push(index),
            None => {
                indices.push(entries.len() + appended.len());
                appended.push(entry);
            }
        }
    }
    drop(known);
    entries.extend(appended);
    node.entries.extend(indices);
    node.entries_loaded = true;
    Ok(())
}

/// Whether a per-file error means the file went away or cannot be opened,
/// which a scan skips, rather than something wrong with the scan itself.
///
/// A temp file deleted between the walk and the read, or a tag locked by
/// tool.exe, used to fail the whole scan (or the 30-second refresh) over one
/// file.
pub(crate) fn skippable_file_error(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(skippable_io_error)
    })
}

/// A file a scan passes over rather than failing on: gone, not ours to read,
/// or (on Windows) held open by another program that shares nothing, such as
/// an editing-kit tool saving it. A sharing or lock violation has no
/// `ErrorKind` of its own, so it is matched by code.
fn skippable_io_error(error: &std::io::Error) -> bool {
    /// `ERROR_SHARING_VIOLATION` and `ERROR_LOCK_VIOLATION`.
    #[cfg(windows)]
    const HELD_BY_ANOTHER_PROGRAM: [i32; 2] = [32, 33];
    #[cfg(windows)]
    if error
        .raw_os_error()
        .is_some_and(|code| HELD_BY_ANOTHER_PROGRAM.contains(&code))
    {
        return true;
    }
    matches!(
        error.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
    )
}

/// A walk entry, or `None` for one below the root that vanished or cannot be
/// read. An error on the root itself still fails: an unreadable tags folder is
/// not an empty one.
/// A folder below the walk's start whose name starts with `.`: a repository
/// kept inside the tags folder (`.git`, whose objects the folder watch
/// already ignores) or a tool's cache, never tags. Walking it opened every
/// object file in it on every scan and refresh.
pub(crate) fn is_hidden_folder(item: &walkdir::DirEntry) -> bool {
    item.depth() > 0
        && item.file_type().is_dir()
        && item.file_name().to_str().is_some_and(|name| name.starts_with('.'))
}

pub(crate) fn walk_item(
    item: std::result::Result<walkdir::DirEntry, walkdir::Error>,
) -> Result<Option<walkdir::DirEntry>> {
    match item {
        Ok(item) => Ok(Some(item)),
        Err(error)
            if error.depth() > 0
                && error
                    .io_error()
                    .is_some_and(skippable_io_error) =>
        {
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

/// Recursively scans one source-relative subtree without progress reporting.
pub fn scan_folder_subtree_entries(
    root: &Path,
    rel_path: &Path,
    names: &TagNameIndex,
) -> Result<Vec<TagEntry>> {
    scan_folder_subtree_entries_with_progress(root, rel_path, names, |_| Ok(()))
}

/// Recursively scans one source-relative subtree and reports monotonic counts.
/// Symlinks are not followed, preventing scans from escaping or cycling beneath
/// the selected tags root.
///
/// An error from `progress` abandons the scan and is returned, as the
/// refresh's does: a kit closed or reloaded mid-scan need not keep every core
/// busy probing headers for a result that will be thrown away. It is asked
/// every few hundred files, while walking and while probing.
pub fn scan_folder_subtree_entries_with_progress<F>(
    root: &Path,
    rel_path: &Path,
    names: &TagNameIndex,
    progress: F,
) -> Result<Vec<TagEntry>>
where
    F: Fn(EntryIndexScanProgress) -> Result<()> + Sync,
{
    // Respelled as the sibling scanners do: a folder restored from the
    // session can come back spelled with '/', which joined to a Windows root
    // as it is would key its tags differently from a full scan.
    let rel_path: PathBuf = rel_path.components().collect();
    let folder = root.join(&rel_path);
    let mut paths = Vec::new();
    for item in WalkDir::new(&folder).follow_links(false).into_iter().filter_entry(|item| !is_hidden_folder(item)) {
        let Some(item) = walk_item(item)? else {
            continue;
        };
        if !item.file_type().is_file() {
            continue;
        }
        paths.push(item.into_path());
        if paths.len().is_multiple_of(1024) {
            progress(EntryIndexScanProgress::default())?;
        }
    }

    let total = paths.len();
    progress(EntryIndexScanProgress {
        processed: 0,
        total,
        matched: 0,
    })?;

    let worker_count = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1)
        .clamp(1, paths.len().max(1));
    let chunk_size = paths.len().div_ceil(worker_count).max(1);
    let mut probed = Vec::new();
    let processed = AtomicUsize::new(0);
    let matched = AtomicUsize::new(0);
    // The count last reported. Workers report under this lock, and only a
    // count above it, so the reports are monotonic however the threads
    // interleave. It's taken once every 256 files.
    let reported = std::sync::Mutex::new(0usize);

    std::thread::scope(|scope| -> Result<()> {
        let mut handles = Vec::new();
        for chunk in paths.chunks(chunk_size) {
            let progress = &progress;
            let processed = &processed;
            let matched = &matched;
            let reported = &reported;
            handles.push(scope.spawn(move || -> Result<Vec<(PathBuf, u32)>> {
                let mut chunk_entries = Vec::new();
                for path in chunk {
                    let probed = match probe_tag_group(path) {
                        Ok(probed) => probed,
                        Err(error) if skippable_file_error(&error) => None,
                        Err(error) => return Err(error),
                    };
                    if let Some(group_tag) = probed {
                        matched.fetch_add(1, Ordering::Relaxed);
                        chunk_entries.push((path.clone(), group_tag));
                    }
                    let processed_now = processed.fetch_add(1, Ordering::Relaxed) + 1;
                    if processed_now == total || processed_now.is_multiple_of(256) {
                        let mut last = reported.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        if processed_now > *last {
                            *last = processed_now;
                            progress(EntryIndexScanProgress {
                                processed: processed_now,
                                total,
                                matched: matched.load(Ordering::Relaxed),
                            })?;
                        }
                    }
                }
                Ok(chunk_entries)
            }));
        }

        for handle in handles {
            let chunk_entries = handle
                .join()
                .map_err(|_| anyhow!("tag index worker panicked"))??;
            probed.extend(chunk_entries);
        }
        Ok(())
    })?;
    progress(EntryIndexScanProgress {
        processed: total,
        total,
        matched: matched.load(Ordering::Relaxed),
    })?;

    let mut entries: Vec<TagEntry> = probed
        .into_iter()
        .map(|(path, group_tag)| walked_entry(root, path, group_tag, names))
        .collect();
    entries.sort_by_cached_key(|a| natural_key(&a.display_path));
    Ok(entries)
}

/// The entry of a tag file at `path`, spelled as a walk of `root` spells it,
/// whose group is `group_tag`.
fn walked_entry(root: &Path, path: PathBuf, group_tag: u32, names: &TagNameIndex) -> TagEntry {
    let rel = path.strip_prefix(root).unwrap_or(path.as_path());
    let group_name = names.name_for(group_tag).map(str::to_owned);
    let display_path = display_path_with_friendly_extension(rel, group_tag, names);
    TagEntry {
        key: file_entry_key(&path),
        display_path,
        group_tag,
        group_name,
        location: TagEntryLocation::LooseFile(path),
    }
}

/// [`loose_file_entry`] for a path a walk of `root` produced, which is
/// already spelled as the disk has it: no directory is listed to respell it,
/// where a refresh after a checkout would otherwise list every directory on
/// the path of every changed file.
pub(super) fn loose_entry_from_walk(root: &Path, path: &Path, names: &TagNameIndex) -> Result<Option<TagEntry>> {
    Ok(probe_tag_group(path)?.map(|group_tag| walked_entry(root, path.to_path_buf(), group_tag, names)))
}

// Entry keys are built in `crate::core::tag_key`.
pub(crate) use crate::core::tag_key::{cache_entry_key, container_entry_key, file_entry_key};

/// The label a container's tags are keyed under: its `.utoc` file stem, so a
/// renamed mod or a renumbered chunk changes every key in it.
pub(crate) fn container_chunk_label(utoc: &Path) -> String {
    utoc.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("container")
        .to_string()
}

/// `path` spelled on `root` as the source holds it, or `None` when it is not
/// under `root`.
///
/// A loose entry's key is `file:` plus its path, and the folder scan builds
/// those paths by joining names onto the root it was given. Canonicalizing is
/// the right way to decide whether a path is inside the root, but not a way to
/// spell it: on Windows it adds `\\?\`, on macOS it resolves `/var` to
/// `/private/var`, and an entry built from that form gets a key the scan never
/// produces, so the same tag is listed twice under two keys.
pub fn path_on_root(root: &Path, path: &Path) -> std::io::Result<Option<PathBuf>> {
    let canonical_root = std::fs::canonicalize(root)?;
    let canonical = std::fs::canonicalize(path)?;
    Ok(canonical
        .strip_prefix(&canonical_root)
        .ok()
        .map(|relative| root.join(relative)))
}

/// `path` under `root` spelled as the folder scan spells it: the root as
/// given, then each name below it as its directory lists it, joined with the
/// platform's separator. A path outside `root` comes back as it is.
///
/// A caller's path may have been joined from a tag reference, which names
/// folders in whatever case the tag was written with. Windows and macOS find
/// the file either way, so the tag opens, but the scan lists the name the
/// directory holds, and a key built from the reference's spelling is one the
/// scan never produces: the next index refresh dropped the tab's entry and it
/// read "This tag is no longer in the source". A name no listing holds is
/// kept as given.
pub fn path_spelled_on_disk(root: &Path, path: &Path) -> PathBuf {
    let Ok(relative) = path.strip_prefix(root) else {
        return path.to_path_buf();
    };
    let mut spelled = root.to_path_buf();
    for component in relative.components() {
        let name = component.as_os_str();
        let listed = match component {
            std::path::Component::Normal(_) => listed_name(&spelled, name),
            _ => None,
        };
        spelled.push(listed.as_deref().unwrap_or(name));
    }
    spelled
}

/// The name `folder` lists for `name`: `name` itself when it is there, else
/// the first that differs from it only in ASCII letter case.
fn listed_name(folder: &Path, name: &std::ffi::OsStr) -> Option<std::ffi::OsString> {
    let wanted = name.to_string_lossy();
    let mut folded = None;
    for item in std::fs::read_dir(folder).ok()?.flatten() {
        let listed = item.file_name();
        if listed == name {
            return Some(listed);
        }
        if folded.is_none() && listed.to_string_lossy().eq_ignore_ascii_case(&wanted) {
            folded = Some(listed);
        }
    }
    folded
}

/// Probes one loose file and returns its stable source entry when it is a tag.
/// Group detection is source-aware and must not be replaced by extension alone.
pub fn loose_file_entry(
    root: &Path,
    path: &Path,
    names: &TagNameIndex,
) -> Result<Option<TagEntry>> {
    let Some(group_tag) = probe_tag_group(path)? else {
        return Ok(None);
    };
    // The folder scan's path is the root as given plus what it walked, joined
    // with the platform's separator. A caller's path may have been joined from
    // a `/`-separated relative path, which on Windows leaves both separators
    // in it, or from a reference in another letter case: either way a key
    // the scan never produces. Spell it as the scan would.
    let path = path_spelled_on_disk(root, path);
    Ok(Some(walked_entry(root, path, group_tag, names)))
}

pub(crate) fn build_folder_directory_tree(root: &Path) -> Result<TagTree> {
    Ok(TagTree { children: list_direct_child_nodes(root, Path::new(""))?, ..Default::default() })
}

/// Remove a tag without unloading folders, remapping every positional entry
/// index after compacting the lazy list. Empty directories stay materialized.
pub(super) fn remove_loaded_folder_entry(tree: &mut TagTree, entries: &mut Vec<TagEntry>, key: &str) {
    retain_loaded_folder_entries(tree, entries, |entry| entry.key != key);
}

/// Put the lazy list's entry at `index` into a loose folder's tree where it is
/// already loaded, without unloading anything.
///
/// Re-listing the whole tree would replace every expanded folder with an
/// unloaded one: their rows vanish for a frame and the browser's scroll offset
/// is clamped to the top before they load again. Here a loaded folder gains
/// the entry in its sorted place, a loaded parent gains a folder node the tag
/// was saved into, and anything not loaded yet is left to pick the entry up
/// when it is expanded (`load_folder_node_entries` keeps its slot).
pub(super) fn insert_loaded_folder_entry(
    tree: &mut TagTree,
    root: &Path,
    entries: &[TagEntry],
    index: usize,
) {
    let Some(TagEntryLocation::LooseFile(path)) = entries.get(index).map(|entry| &entry.location)
    else {
        return;
    };
    let Some(folder) = path.strip_prefix(root).ok().and_then(Path::parent) else {
        return;
    };
    let folders: Vec<_> = folder.components().collect();
    if folders.is_empty() {
        // The root's own tags are not listed by the lazy tree.
        return;
    }
    let mut nodes = &mut tree.children;
    let mut rel_path = PathBuf::new();
    for (depth, component) in folders.iter().enumerate() {
        rel_path.push(component);
        let position = match nodes.iter().position(|node| node.rel_path == rel_path) {
            Some(position) => position,
            None => {
                // A folder the save created: listed beside its siblings, and
                // loaded when it is first expanded.
                let node = build_folder_node(rel_path.clone());
                let key = natural_key(&node.label);
                let at = nodes.partition_point(|sibling| natural_key(&sibling.label) < key);
                nodes.insert(at, node);
                return;
            }
        };
        let node = &mut nodes[position];
        if depth + 1 == folders.len() {
            if node.entries_loaded && !node.entries.contains(&index) {
                let key = natural_key(&entries[index].display_path);
                let at = node
                    .entries
                    .partition_point(|&other| natural_key(&entries[other].display_path) < key);
                node.entries.insert(at, index);
            }
            return;
        }
        if !node.children_loaded {
            return;
        }
        nodes = &mut node.children;
    }
}

/// Compact a lazy browser's entries once while preserving loaded directories
/// and remapping every node's positional indices.
pub(crate) fn retain_loaded_folder_entries(
    tree: &mut TagTree, entries: &mut Vec<TagEntry>, mut keep: impl FnMut(&TagEntry) -> bool,
) {
    let mut indices = Vec::with_capacity(entries.len());
    let mut next = 0;
    entries.retain(|entry| {
        let keep = keep(entry);
        indices.push(keep.then_some(next));
        if keep { next += 1; }
        keep
    });
    fn remap(entries: &mut Vec<usize>, children: &mut [TagTreeNode], indices: &[Option<usize>]) {
        entries.retain_mut(|index| {
            if let Some(next) = indices[*index] {
                *index = next;
                true
            } else {
                false
            }
        });
        for child in children {
            remap(&mut child.entries, &mut child.children, indices);
        }
    }
    remap(&mut tree.entries, &mut tree.children, &indices);
}

fn list_direct_child_nodes(root: &Path, rel_path: &Path) -> Result<Vec<TagTreeNode>> {
    let rel_path: PathBuf = rel_path.components().collect();
    let folder = root.join(&rel_path);
    let mut children = Vec::new();
    for item in std::fs::read_dir(&folder)
        .with_context(|| format!("failed to read {}", folder.display()))?
    {
        let item = item?;
        let file_type = item.file_type()?;
        if !file_type.is_dir() {
            continue;
        }
        let label = item.file_name().to_string_lossy().into_owned();
        children.push(build_folder_node(rel_path.join(label)));
    }
    children.sort_by_cached_key(|a| natural_key(&a.label));
    Ok(children)
}

fn build_folder_node(rel_path: PathBuf) -> TagTreeNode {
    let label = rel_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned();
    TagTreeNode {
        label,
        rel_path,
        children: Vec::new(),
        children_loaded: false,
        entries: Vec::new(),
        entries_loaded: false,
        // Loose folders are real directories on disk, so none of them is pending.
        pending: false,
    }
}

fn scan_folder_direct_entries(
    root: &Path,
    folder: &Path,
    names: &TagNameIndex,
) -> Result<Vec<TagEntry>> {
    let mut entries = Vec::new();
    // One file gone, not ours to read or held open by a kit tool is passed
    // over, as the subtree scan and the refresh do; it used to fail the
    // whole folder's expansion.
    for item in
        std::fs::read_dir(folder).with_context(|| format!("failed to read {}", folder.display()))?
    {
        let item = match item {
            Ok(item) => item,
            Err(error) if skippable_io_error(&error) => continue,
            Err(error) => return Err(error.into()),
        };
        match item.file_type() {
            Ok(kind) if kind.is_file() => {}
            Ok(_) => continue,
            Err(error) if skippable_io_error(&error) => continue,
            Err(error) => return Err(error.into()),
        }
        let path = item.path();
        let group_tag = match probe_tag_group(&path) {
            Ok(Some(group_tag)) => group_tag,
            Ok(None) => continue,
            Err(error) if skippable_file_error(&error) => continue,
            Err(error) => return Err(error),
        };
        let rel = path.strip_prefix(root).unwrap_or(path.as_path());
        let group_name = names.name_for(group_tag).map(str::to_owned);
        let display_path = display_path_with_friendly_extension(rel, group_tag, names);
        entries.push(TagEntry {
            key: file_entry_key(&path),
            display_path,
            group_tag,
            group_name,
            location: TagEntryLocation::LooseFile(path),
        });
    }
    Ok(entries)
}

/// The group a file's header names, or `None` when it is not a tag. Reads
/// the first 64 bytes only.
pub fn probe_tag_group(path: &Path) -> Result<Option<u32>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    if len < 64 {
        return Ok(None);
    }

    let mut header = [0u8; 64];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut header)?;
    if blam_tags::halo5::looks_like_halo5(&header) {
        return Ok(halo5_group_for_path(path));
    }
    if let Some((classic, _)) = ClassicHeader::parse(&header) {
        return Ok(Some(u32::from_be_bytes(classic.group_tag)));
    }
    match &header[60..64] {
        b"MALB" => Ok(Some(u32::from_le_bytes([
            header[48], header[49], header[50], header[51],
        ]))),
        b"BLAM" => Ok(Some(u32::from_be_bytes([
            header[48], header[49], header[50], header[51],
        ]))),
        _ => Ok(None),
    }
}

/// A Halo 5 tag's group comes from its extension, and the shared index can't be
/// asked: `.particle_model` is Halo 2's `PRTM` there, not Halo 5's `pmdf`.
pub(super) fn halo5_group_for_path(path: &Path) -> Option<u32> {
    let extension = path.extension()?.to_str()?;
    TagNameIndex::halo5()?.group_tag_for(extension)
}

/// Files a folder with no tags near the top is searched through before giving up.
const HALO5_FOLDER_PROBE_LIMIT: usize = 4096;

/// Whether a folder's first tag is a Halo 5 tag. Nothing else identifies these
/// folders: they have no editing kit to detect.
pub(super) fn folder_holds_halo5_tags(root: &Path) -> bool {
    WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .flatten()
        .filter(|item| item.file_type().is_file())
        .take(HALO5_FOLDER_PROBE_LIMIT)
        .find_map(|item| {
            probe_tag_group(item.path()).ok().flatten()?;
            let mut header = [0u8; 8];
            File::open(item.path()).ok()?.read_exact(&mut header).ok()?;
            Some(blam_tags::halo5::looks_like_halo5(&header))
        })
        .unwrap_or(false)
}

/// A node's children in natural order, letter case aside, as every source
/// sorts its entries: the map's own order is byte order, which put `Zeta`
/// before `alpha`. Same-named children keep the map's order.
fn finish_children(
    children: std::collections::BTreeMap<String, TreeBuildNode>,
    parent: &Path,
) -> Vec<TagTreeNode> {
    let mut children: Vec<(String, TreeBuildNode)> = children.into_iter().collect();
    children.sort_by_cached_key(|(label, _)| natural_key(label));
    children.into_iter().map(|(label, node)| finish_node(label, node, parent)).collect()
}

fn finish_node(label: String, node: TreeBuildNode, parent: &Path) -> TagTreeNode {
    let rel_path = parent.join(&label);
    let children = finish_children(node.children, &rel_path);
    TagTreeNode {
        label,
        rel_path,
        children,
        entries: node.entries,
        pending: node.pending,
        ..Default::default()
    }
}

fn split_display_path(path: &str) -> Vec<String> {
    tag_path::segments(path).map(str::to_owned).collect()
}

/// The tag path of a path relative to the tags folder.
pub(super) fn path_to_display(path: &Path) -> String {
    tag_path::relative_tag_path(path)
}

/// A tag file's display path: its path with the file's own extension
/// replaced by the group's friendly name. Only the file name's extension is
/// replaced; a dot in a folder name is part of the folder.
pub(super) fn display_path_with_friendly_extension(
    path: &Path,
    group_tag: u32,
    names: &TagNameIndex,
) -> String {
    let display = path_to_display(path);
    let extension = friendly_extension(group_tag, names);
    match leaf_extension_dot(&display) {
        Some(dot) => format!("{}.{extension}", &display[..dot]),
        None => format!("{display}.{extension}"),
    }
}

/// A display path for a tag *name*, such as a monolithic cache's tag name or a
/// container's logical path: names that carry no file extension.
///
/// A dot in such a name is part of the name (`piston_close2.l`, a folder
/// called `v1.2`), so the friendly extension is appended. This used to cut at
/// the last dot anywhere in the path and replace what followed, turning
/// `piston_close2.l` into `piston_close2.sound` and `levels/v1.2/bitmaps/rock`
/// into `levels/v1.bitmap`. Only a final suffix that already names this
/// group (`.bipd`, `.biped`) is replaced instead of doubled.
pub(super) fn display_str_with_friendly_extension(
    display: &str,
    group_tag: u32,
    names: &TagNameIndex,
) -> String {
    let extension = friendly_extension(group_tag, names);
    if let Some(dot) = leaf_extension_dot(display)
        && suffix_names_group(&display[dot + 1..], group_tag, names)
    {
        return format!("{}.{extension}", &display[..dot]);
    }
    format!("{display}.{extension}")
}

/// Where the last dot of the final path component is, when it is not the
/// first character of the path.
fn leaf_extension_dot(display: &str) -> Option<usize> {
    let leaf_start = display.rfind(tag_path::SEPARATOR).map_or(0, |separator| separator + 1);
    let dot = leaf_start + display[leaf_start..].rfind('.')?;
    (dot > 0).then_some(dot)
}

/// Whether `suffix` is one of the names this group goes by: its friendly
/// name, its four-character code, or the engine table's name for it.
fn suffix_names_group(suffix: &str, group_tag: u32, names: &TagNameIndex) -> bool {
    let fourcc = format_group_tag(group_tag);
    [
        names.name_for(group_tag),
        group_tag_to_extension(group_tag),
        Some(fourcc.trim_end()),
    ]
    .into_iter()
    .flatten()
    .any(|name| name.eq_ignore_ascii_case(suffix))
}

/// The extension a group's tags display with: the game's own definitions,
/// then the engine's cross-game table, which only runs before definitions
/// have loaded.
///
/// A hand-kept table used to sit ahead of the engine's. It agreed with it
/// everywhere but two rows: `bloc` as `device_control` (it is `crate` in every
/// game that has it) and a `crat` group that no game has.
fn friendly_extension(group_tag: u32, names: &TagNameIndex) -> String {
    names
        .name_for(group_tag)
        .or_else(|| group_tag_to_extension(group_tag))
        .map(str::to_owned)
        .unwrap_or_else(|| format_group_tag(group_tag))
}

/// The order tag paths sort in: without case, and with the separator before
/// every character a name can hold, so a folder's tags sort ahead of a sibling
/// whose name merely starts the same way.
pub fn natural_key(value: &str) -> String {
    value.to_ascii_lowercase().replace(tag_path::SEPARATOR, "\u{1}")
}

/// Insert `entry` into a list already ordered by [`natural_key`], returning the
/// position it landed at.
///
/// Every source sorts its entries this way once, at mount, and `build_tree`
/// stores positional indices — so a folder is drawn in entry-vector order under
/// `BrowserSort::Natural`. An entry that is pushed rather than inserted lands at
/// the bottom of its folder instead of beside its neighbours, which reads as
/// "the new tag never appeared". A list that is not sorted still gets a valid
/// insertion; it simply has no ordering to preserve.
pub fn insert_entry_sorted(entries: &mut Vec<TagEntry>, entry: TagEntry) -> usize {
    let key = natural_key(&entry.display_path);
    let position = entries.partition_point(|existing| natural_key(&existing.display_path) <= key);
    entries.insert(position, entry);
    position
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::bundled::locate_definitions_root;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    /// Which file errors a scan passes over. Anything else still fails it.
    /// `entry_in_group_label` is `group_tree_label(entry) == label`, without the label.
    /// Every way the two-word form can be got wrong, in both directions: a group whose
    /// indexed name only restates its fourcc in other case (the engine's own name replaces
    /// it), a group with no name anywhere, a name equal to the fourcc, a short tag padded
    /// with spaces, and a label that belongs to some other entry.
    #[test]
    fn a_group_label_is_matched_without_building_it() {
        let case = |tag: &[u8; 4], name: Option<&str>| TagEntry {
            key: "file:x".to_owned(),
            display_path: r"ui\x.bitmap".to_owned(),
            group_tag: u32::from_be_bytes(*tag),
            group_name: name.map(str::to_owned),
            location: TagEntryLocation::LooseFile(std::path::PathBuf::from("/ek/tags/x")),
        };
        let cases: [(&[u8; 4], Option<&str>); 8] = [
            (b"bitm", Some("bitmap")),
            (b"bitm", Some("Bit Map")),
            (b"bitm", Some("BITM")),
            (b"bitm", Some("bitm")),
            (b"bitm", None),
            (b"zzzz", None),
            (b"zzzz", Some("zzzz")),
            (b"mo  ", Some("model")),
        ];
        for (tag, name) in cases {
            let entry = case(tag, name);
            let built = group_tree_label(&entry);
            assert!(
                entry_in_group_label(&entry, &built),
                "`{built:?}` is the label this entry is filed under, and the in-place test \
                 said no"
            );
            let fourcc = format_group_tag(u32::from_be_bytes(*tag));
            for wrong in [
                "bitmap bitm".to_owned(),
                fourcc.clone(),
                format!("{fourcc} {fourcc}"),
                built.chars().rev().collect(),
                format!("{built} "),
                String::new(),
                "ünïcode group".to_owned(),
            ] {
                if wrong == built {
                    continue;
                }
                assert!(
                    !entry_in_group_label(&entry, &wrong),
                    "`{wrong:?}` is not this entry's label, and the in-place test said yes"
                );
            }
        }
        // A name with multi-byte characters, compared as bytes.
        let entry = case(b"grp1", Some("ünïcode group"));
        assert!(entry_in_group_label(&entry, &group_tree_label(&entry)));
        assert!(!entry_in_group_label(&entry, "unicode group"));
        // A fourcc that is not valid UTF-8 is a broken index; `format_group_tag` puts
        // replacement characters in it, and this asks that rather than guessing.
        let broken = case(&[0xFF, 0xFE, b'x', b' '], Some("broken"));
        assert!(entry_in_group_label(&broken, &group_tree_label(&broken)));
        assert!(!entry_in_group_label(&broken, "broken \u{FFFD}"));
    }

    #[test]
    fn a_scan_skips_missing_unreadable_and_held_files_only() {
        use std::io::{Error, ErrorKind};
        assert!(skippable_io_error(&Error::from(ErrorKind::NotFound)));
        assert!(skippable_io_error(&Error::from(ErrorKind::PermissionDenied)));
        assert!(!skippable_io_error(&Error::from(ErrorKind::InvalidData)));
        assert!(!skippable_io_error(&Error::from(ErrorKind::UnexpectedEof)));
        #[cfg(windows)]
        {
            // ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION, ERROR_ACCESS_DENIED.
            assert!(skippable_io_error(&Error::from_raw_os_error(32)));
            assert!(skippable_io_error(&Error::from_raw_os_error(33)));
            assert!(skippable_io_error(&Error::from_raw_os_error(5)));
            // ERROR_INVALID_HANDLE is not a reason to skip.
            assert!(!skippable_io_error(&Error::from_raw_os_error(6)));
        }
    }

    /// A file the user may not read is left out of one folder's listing,
    /// which finishes with the rest instead of failing the expansion.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_file_is_skipped_by_a_folder_listing() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!(
            "baboon-unreadable-listing-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let mut header = [0u8; 64];
        header[48..52].copy_from_slice(b"weap");
        header[60..64].copy_from_slice(b"BLAM");
        fs::write(root.join("free.weapon"), header).unwrap();
        let locked = root.join("locked.weapon");
        fs::write(&locked, header).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(&locked).is_ok() {
            // Running with privileges that read it anyway: nothing to test.
            eprintln!("skipping: the locked file is still readable here");
        } else {
            let entries = scan_folder_direct_entries(&root, &root, &TagNameIndex::default())
                .expect("the listing finishes");
            assert_eq!(entries.len(), 1);
        }
        let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o644));
        let _ = fs::remove_dir_all(&root);
    }

    /// A tag another program holds open without sharing (a kit tool saving
    /// it) is left out of a folder scan, which finishes with the rest.
    #[cfg(windows)]
    #[test]
    fn a_tag_held_open_without_sharing_is_skipped_by_a_scan() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = std::env::temp_dir().join(format!(
            "baboon-locked-scan-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let mut header = [0u8; 64];
        header[48..52].copy_from_slice(b"weap");
        header[60..64].copy_from_slice(b"BLAM");
        fs::write(root.join("free.weapon"), header).unwrap();
        fs::write(root.join("held.weapon"), header).unwrap();
        let scan = || {
            scan_folder_subtree_entries(&root, Path::new(""), &TagNameIndex::default())
                .map(|entries| entries.len())
        };
        assert_eq!(scan().unwrap(), 2);

        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(root.join("held.weapon"))
            .unwrap();
        let blocked = fs::File::open(root.join("held.weapon")).unwrap_err();
        assert_eq!(blocked.raw_os_error(), Some(32), "{blocked}");
        assert_eq!(scan().expect("the scan finishes"), 1);

        drop(held);
        assert_eq!(scan().unwrap(), 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn detect_game_from_game_id_folder_name() {
        // A folder named after the game (not the EK) must still resolve, so the
        // definitions/per-game features (incl. the doc overlay) work.
        assert_eq!(
            detect_ek_game(Path::new("/Users/x/Halo/halo3_mcc/tags/objects")),
            Some(GameId::Halo3)
        );
        assert_eq!(
            detect_ek_game(Path::new("/data/haloreach_mcc/tags")),
            Some(GameId::HaloReach)
        );
        // EK-style names still work.
        assert_eq!(detect_ek_game(Path::new("/x/H3EK/tags")), Some(GameId::Halo3));
    }

    fn temp_dir(name: &str) -> PathBuf {
        crate::core::test_kits::unique_temp_path(name)
    }

    fn write_fake_tag(path: &Path, group: [u8; 4]) {
        let mut bytes = [0u8; 64];
        let group_tag = u32::from_be_bytes(group);
        bytes[48..52].copy_from_slice(&group_tag.to_le_bytes());
        bytes[60..64].copy_from_slice(b"MALB");
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn normalizes_blob_index_to_parent_cache_root() {
        let root = PathBuf::from(r"C:\tags\tag_cache");
        let blob = root.join("blob_index.dat");
        assert_eq!(normalize_blob_index_path(&blob).unwrap(), root);
        assert!(normalize_blob_index_path(&root.join("tag_blob.dat")).is_err());
    }

    #[test]
    fn a_built_trees_folders_sort_naturally_whatever_their_case() {
        let entry = |display_path: &str| TagEntry {
            key: format!("file:{display_path}"),
            display_path: display_path.to_owned(),
            group_tag: 0,
            group_name: None,
            location: TagEntryLocation::LooseFile(PathBuf::from(display_path)),
        };
        let entries = [entry(r"Zeta\a.bitmap"), entry(r"alpha\b.bitmap")];
        let tree = build_tree_beneath(&entries, Path::new(""));
        let labels: Vec<&str> = tree.children.iter().map(|node| node.label.as_str()).collect();
        assert_eq!(labels, ["alpha", "Zeta"]);
    }

    /// A subtree typed with '/' keys its tags as the full scan does. On
    /// Windows the separator used to survive into the key.
    #[test]
    fn a_subtree_spelled_with_slashes_keys_its_tags_as_the_full_scan() {
        let root = temp_dir("subtree_slashes");
        fs::create_dir_all(root.join("objects").join("characters")).unwrap();
        write_fake_tag(&root.join("objects").join("characters").join("test.biped"), *b"bipd");
        let index = TagNameIndex::default();
        let full = scan_folder_subtree_entries(&root, Path::new(""), &index).unwrap();
        let subtree = scan_folder_subtree_entries(&root, Path::new("objects/characters"), &index).unwrap();
        fs::remove_dir_all(&root).unwrap();
        let keys = |entries: &[TagEntry]| entries.iter().map(|entry| entry.key.clone()).collect::<Vec<_>>();
        assert_eq!(keys(&subtree), keys(&full));
    }

    #[test]
    fn scans_loose_folder_with_header_probe() {
        let root = temp_dir("scan");
        fs::create_dir_all(root.join("objects/characters")).unwrap();
        write_fake_tag(&root.join("objects/characters/test.biped"), *b"bipd");
        fs::write(root.join("not_a_tag.txt"), b"hello").unwrap();

        let index = TagNameIndex::default();
        let entries = scan_folder_subtree_entries(&root, Path::new(""), &index).unwrap();
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].display_path, "objects\\characters\\test.biped");
        assert_eq!(format_group_tag(entries[0].group_tag), "bipd");
    }

    #[test]
    fn loose_file_entry_matches_scanned_folder_entry_metadata() {
        let root = temp_dir("drop_entry");
        fs::create_dir_all(root.join("objects/characters/brute")).unwrap();
        let path = root
            .join("objects")
            .join("characters")
            .join("brute")
            .join("brute.shader");
        write_fake_tag(&path, *b"shdr");

        let names = TagNameIndex::default();
        let entry = loose_file_entry(&root, &path, &names)
            .unwrap()
            .expect("fake tag should probe as a tag");
        let scanned = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(scanned.len(), 1);
        assert_eq!(entry.key, scanned[0].key);
        assert_eq!(entry.display_path, "objects\\characters\\brute\\brute.shader");
        assert_eq!(entry.display_path, scanned[0].display_path);
        assert_eq!(entry.group_tag, scanned[0].group_tag);
    }

    /// A path written in another letter case comes back as the directories
    /// list it, so its entry gets the key the scan gives the same file.
    #[test]
    fn a_path_in_another_letter_case_is_spelled_as_the_scan_spells_it() {
        let root = temp_dir("disk_spelling");
        let folder = root.join("Levels").join("A10").join("Bitmaps");
        fs::create_dir_all(&folder).unwrap();
        write_fake_tag(&folder.join("Armor.bitmap"), *b"bitm");
        let names = TagNameIndex::default();

        // Only the listings are read, so this holds on a case-sensitive file
        // system too, where the typed path names no file.
        let typed = root.join("levels").join("a10").join("bitmaps").join("ARMOR.bitmap");
        assert_eq!(path_spelled_on_disk(&root, &typed), folder.join("Armor.bitmap"));
        assert_eq!(
            path_spelled_on_disk(&root, &root.join("levels").join("gone").join("x.bitmap")),
            root.join("Levels").join("gone").join("x.bitmap"),
            "a name no listing holds is kept as given",
        );
        assert_eq!(path_spelled_on_disk(&root, Path::new("/elsewhere/Levels/x.bitmap")), Path::new("/elsewhere/Levels/x.bitmap"));

        // Where the file system ignores case, the typed path opens the file,
        // and its entry is the scan's.
        let scanned = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        let entry = typed.exists().then(|| loose_file_entry(&root, &typed, &names).unwrap().unwrap());
        fs::remove_dir_all(&root).unwrap();
        if let Some(entry) = entry {
            assert_eq!(entry.key, scanned[0].key);
            assert_eq!(entry.display_path, scanned[0].display_path);
        }
    }

    fn unique_game(name: &str) -> String {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!("{name}_{stamp}")
    }

    fn remove_test_index(game: &str) {
        let _ = fs::remove_file(index_path(game));
        let _ = fs::remove_file(reverse_dependency_index_path(game));
        if let Ok(conn) = open_index_db() {
            let _ = conn.execute("DELETE FROM sources WHERE game = ?1", params![game]);
            let _ = conn.execute("DELETE FROM legacy_imports WHERE game = ?1", params![game]);
        }
    }

    fn write_fake_tag_with_padding(path: &Path, group: [u8; 4], padding: usize) {
        let mut bytes = vec![0u8; 64 + padding];
        let group_tag = u32::from_be_bytes(group);
        bytes[48..52].copy_from_slice(&group_tag.to_le_bytes());
        bytes[60..64].copy_from_slice(b"MALB");
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn entry_index_refresh_reuses_unchanged_metadata() {
        let root = temp_dir("index_refresh_unchanged");
        let game = unique_game("index_refresh_unchanged");
        fs::create_dir_all(root.join("objects")).unwrap();
        write_fake_tag(&root.join("objects/a.model"), *b"hlmt");
        write_fake_tag(&root.join("objects/b.shader"), *b"shdr");
        let names = TagNameIndex::default();
        let entries = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&game, &root, &entries).unwrap();

        let refresh = refresh_entry_index(&game, &root, &names).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert!(!refresh.changed);
        assert_eq!(refresh.added, 0);
        assert_eq!(refresh.updated, 0);
        assert_eq!(refresh.removed, 0);
        assert_eq!(refresh.entries.len(), 2);
    }

    /// The refresh fans its per-file work out across every core, so its result
    /// must not depend on how the files happened to be split between workers.
    ///
    /// Run with one worker and with seven, so the comparison holds on any
    /// machine (chunking follows the worker count, not the file count: a
    /// one-core runner made one chunk however many files there were), over a
    /// mix of tags, non-tags, and a changed file, so the merged counts and the
    /// final ordering are exercised rather than a single worker's happy path.
    #[test]
    fn entry_index_refresh_is_the_same_however_it_is_split_across_workers() {
        for workers in [1, 7] {
            crate::core::source::ENTRY_REFRESH_WORKERS.with(|count| count.set(Some(workers)));
            entry_index_refresh_split_across_workers(workers);
        }
        crate::core::source::ENTRY_REFRESH_WORKERS.with(|count| count.set(None));
    }

    fn entry_index_refresh_split_across_workers(workers: usize) {
        let root = temp_dir(&format!("index_refresh_parallel_{workers}"));
        let game = unique_game(&format!("index_refresh_parallel_{workers}"));
        fs::create_dir_all(root.join("objects")).unwrap();
        for i in 0..400 {
            write_fake_tag(&root.join(format!("objects/tag{i:03}.model")), *b"hlmt");
        }
        // Not tags: they must be walked, counted as seen, and left out.
        for i in 0..40 {
            fs::write(root.join(format!("objects/note{i:02}.txt")), b"not a tag").unwrap();
        }
        let names = TagNameIndex::default();
        let entries = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&game, &root, &entries).unwrap();

        let unchanged = refresh_entry_index(&game, &root, &names).unwrap();
        assert!(!unchanged.changed, "nothing on disk moved");
        assert_eq!(unchanged.added, 0);
        assert_eq!(unchanged.updated, 0);
        assert_eq!(unchanged.removed, 0);
        assert_eq!(unchanged.entries.len(), 400);
        // Sorted, and sorted the same way a full scan sorts — the browser draws
        // folders in entry-vector order.
        assert_eq!(
            unchanged
                .entries
                .iter()
                .map(|entry| entry.display_path.clone())
                .collect::<Vec<_>>(),
            entries
                .iter()
                .map(|entry| entry.display_path.clone())
                .collect::<Vec<_>>()
        );

        // One file changes and one appears; the counts have to survive being
        // tallied by whichever worker happened to see them.
        write_fake_tag(&root.join("objects/tag007.model"), *b"bipd");
        write_fake_tag(&root.join("objects/brand_new.weapon"), *b"weap");
        let changed = refresh_entry_index(&game, &root, &names).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert!(changed.changed);
        assert_eq!(changed.added, 1, "one file appeared");
        assert_eq!(changed.updated, 1, "one file's group changed");
        assert_eq!(changed.removed, 0);
        assert_eq!(changed.entries.len(), 401);
    }

    #[test]
    fn entry_index_refresh_reprobes_changed_files_and_drops_deleted_files() {
        let root = temp_dir("index_refresh_changed");
        let game = unique_game("index_refresh_changed");
        fs::create_dir_all(root.join("objects")).unwrap();
        let changed = root.join("objects/a.model");
        let removed = root.join("objects/b.shader");
        let added = root.join("objects/c.biped");
        write_fake_tag(&changed, *b"hlmt");
        write_fake_tag(&removed, *b"shdr");
        let names = TagNameIndex::default();
        let entries = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&game, &root, &entries).unwrap();

        write_fake_tag_with_padding(&changed, *b"bipd", 1);
        fs::remove_file(&removed).unwrap();
        write_fake_tag(&added, *b"bipd");
        let refresh = refresh_entry_index(&game, &root, &names).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert!(refresh.changed);
        assert_eq!(refresh.added, 1);
        assert_eq!(refresh.updated, 1);
        assert_eq!(refresh.removed, 1);
        let paths = refresh
            .entries
            .iter()
            .map(|entry| entry.display_path.as_str())
            .collect::<Vec<_>>();
        assert_eq!(paths, vec!["objects\\a.biped", "objects\\c.biped"]);
    }

    #[test]
    fn a_scan_whose_progress_says_stop_is_abandoned() {
        let root = temp_dir("scan_cancel");
        fs::create_dir_all(root.join("objects")).unwrap();
        write_fake_tag(&root.join("objects/a.biped"), *b"bipd");
        let calls = AtomicUsize::new(0);
        let result = scan_folder_subtree_entries_with_progress(&root, Path::new(""), &TagNameIndex::default(), |_| {
            calls.fetch_add(1, Ordering::Relaxed);
            Err(anyhow!("the kit closed"))
        });
        fs::remove_dir_all(&root).unwrap();
        let Err(error) = result else { panic!("an abandoned scan returned entries") };
        assert!(error.to_string().contains("the kit closed"), "{error}");
        assert_eq!(calls.load(Ordering::Relaxed), 1, "stopped at the first question");
    }

    #[test]
    fn a_repository_inside_the_tags_folder_is_not_scanned_or_refreshed() {
        let root = temp_dir("hidden_folders");
        fs::create_dir_all(root.join("objects")).unwrap();
        fs::create_dir_all(root.join(".git/objects/ab")).unwrap();
        write_fake_tag(&root.join("objects/a.biped"), *b"bipd");
        // Shaped like a tag, so only the folder decides.
        write_fake_tag(&root.join(".git/objects/ab/cdef"), *b"bipd");
        let names = TagNameIndex::default();
        let scanned = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        let game = unique_game("hidden_folders");
        let refreshed = refresh_entry_index(&game, &root, &names).unwrap();
        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();
        let paths: Vec<_> = scanned.iter().map(|entry| entry.display_path.as_str()).collect();
        assert_eq!(paths, ["objects\\a.biped"]);
        assert_eq!(refreshed.entries.len(), 1);
    }

    #[test]
    fn load_entry_index_accepts_legacy_cache_without_metadata() {
        let root = temp_dir("legacy_index");
        let game = unique_game("legacy_index");
        fs::create_dir_all(root.join("objects")).unwrap();
        let path = root.join("objects/a.model");
        write_fake_tag(&path, *b"hlmt");
        let text = serde_json::to_string(&serde_json::json!({
            "root": root.display().to_string(),
            "entries": [{
                "key": file_entry_key(&path),
                "display_path": "objects/a.model",
                "group_tag": u32::from_be_bytes(*b"hlmt"),
                "group_name": null
            }]
        }))
        .unwrap();
        if let Some(parent) = index_path(&game).parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(index_path(&game), text).unwrap();

        let entries = load_entry_index(&game, &root).unwrap();
        let refresh = refresh_entry_index(&game, &root, &TagNameIndex::default()).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(entries.len(), 1);
        // The JSON held no fingerprint, so the migrated row has none either
        // and the refresh reads the file once rather than trusting the JSON.
        assert!(refresh.changed);
        assert_eq!(refresh.updated, 1);
        assert_eq!(refresh.entries.len(), 1);
    }

    /// A legacy JSON index is imported once. When the root's rows later go
    /// (a schema version raise drops them from view), the JSON, of whatever
    /// age, is not read back in as the current index.
    #[test]
    fn a_legacy_index_is_imported_once() {
        let root = temp_dir("legacy_index_once");
        let game = unique_game("legacy_index_once");
        fs::create_dir_all(root.join("objects")).unwrap();
        let path = root.join("objects/a.model");
        write_fake_tag(&path, *b"hlmt");
        let text = serde_json::to_string(&serde_json::json!({
            "root": root.display().to_string(),
            "entries": [{
                "key": file_entry_key(&path),
                "display_path": "objects/a.model",
                "group_tag": u32::from_be_bytes(*b"hlmt"),
                "group_name": null
            }]
        }))
        .unwrap();
        if let Some(parent) = index_path(&game).parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(index_path(&game), text).unwrap();

        let first = load_entry_index(&game, &root);
        let conn = open_index_db().unwrap();
        conn.execute("DELETE FROM sources WHERE game = ?1", params![game]).unwrap();
        let again = load_entry_index(&game, &root);

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(first.map(|entries| entries.len()), Some(1));
        assert!(again.is_none(), "the JSON was read a second time");
    }

    /// A file changed after the legacy JSON was written is changed to the
    /// refresh that follows the migration. Migrated with the file's current
    /// fingerprint, it looked up to date for good, its old group and path
    /// kept.
    #[test]
    fn a_legacy_index_migrates_with_its_own_fingerprints_not_the_files_current_ones() {
        let root = temp_dir("legacy_index_stale");
        let game = unique_game("legacy_index_stale");
        fs::create_dir_all(root.join("objects")).unwrap();
        let path = root.join("objects/a.model");
        write_fake_tag(&path, *b"hlmt");
        let text = serde_json::to_string(&serde_json::json!({
            "root": root.display().to_string(),
            "entries": [{
                "key": file_entry_key(&path),
                "display_path": "objects/a.model",
                "group_tag": u32::from_be_bytes(*b"hlmt"),
                "group_name": null,
                // What the file was when the JSON was written: not what it is.
                "size": 1,
                "modified_secs": 1,
                "modified_nanos": 0
            }]
        }))
        .unwrap();
        if let Some(parent) = index_path(&game).parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(index_path(&game), text).unwrap();

        let entries = load_entry_index(&game, &root).unwrap();
        let refresh = refresh_entry_index(&game, &root, &TagNameIndex::default()).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(entries.len(), 1);
        assert!(refresh.changed, "the file changed since the JSON was written");
        assert_eq!(refresh.updated, 1);
    }

    /// A one-row upsert leaves the index's entries as a full rewrite of the
    /// new entry set would, but without fingerprints: it writes no references,
    /// so the next refresh has to read those tags. With a current fingerprint
    /// the refresh reused them and their references were never indexed.
    #[test]
    fn entry_index_upsert_matches_a_full_rewrite_and_leaves_the_tags_to_the_refresh() {
        let root = temp_dir("index_upsert");
        let game = unique_game("index_upsert");
        let rewrite_game = unique_game("index_upsert_rewrite");
        fs::create_dir_all(root.join("objects")).unwrap();
        fs::create_dir_all(root.join("saved")).unwrap();
        write_fake_tag(&root.join("objects/a.model"), *b"hlmt");
        let names = TagNameIndex::default();
        let before = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&game, &root, &before).unwrap();

        // A new file, and an existing file rewritten under the same key.
        write_fake_tag(&root.join("saved/b.shader"), *b"shdr");
        write_fake_tag_with_padding(&root.join("objects/a.model"), *b"hlmt", 16);
        let after = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        for entry in &after {
            assert!(upsert_entry_index_row(&game, &root, entry).unwrap());
        }
        save_entry_index(&rewrite_game, &root, &after).unwrap();

        let upserted = load_entry_index(&game, &root).unwrap();
        let rewritten = load_entry_index(&rewrite_game, &root).unwrap();
        let refresh = refresh_entry_index(&game, &root, &names).unwrap();

        remove_test_index(&game);
        remove_test_index(&rewrite_game);
        fs::remove_dir_all(&root).unwrap();

        let paths = |entries: &[TagEntry]| {
            entries
                .iter()
                .map(|entry| {
                    (
                        entry.key.clone(),
                        entry.display_path.clone(),
                        entry.group_tag,
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(upserted.len(), 2);
        assert_eq!(paths(&upserted), paths(&rewritten));
        assert_eq!((refresh.added, refresh.updated, refresh.removed), (0, 2, 0));
        let mut touched: Vec<String> = refresh.touched.iter().map(|entry| entry.key.clone()).collect();
        touched.sort();
        let mut keys: Vec<String> = after.iter().map(|entry| entry.key.clone()).collect();
        keys.sort();
        assert_eq!(touched, keys, "every upserted tag is read by the refresh");
    }

    fn loose_source(
        root: &Path,
        game: Option<GameId>,
        entries: Vec<TagEntry>,
        all: Vec<TagEntry>,
    ) -> LoadedSourceData {
        LoadedSourceData {
            label: "test".to_owned(),
            source: TagSource::LooseFolder {
                root: root.to_path_buf(),
                game,
                definitions_root: PathBuf::new(),
            },
            names: TagNameIndex::default(),
            game,
            entries: entries.into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: all,
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: false,
            chosen_kit_layout: None,
        }
    }

    /// Deleting from an earlier folder must not unload it or leave stale
    /// positional indices in other loaded folders, including nested ones.
    #[test]
    fn removing_a_loose_entry_preserves_loaded_folders_and_remaps_other_folders() {
        let root = temp_dir("remove_loaded_entry");
        for rel in ["a/first.model", "b/nested/second.model", "b/nested/third.model", "unopened/last.model"] {
            let path = root.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            write_fake_tag(&path, *b"hlmt");
        }
        let mut source = loose_source(&root, None, Vec::new(), Vec::new());
        source.tree = build_folder_directory_tree(&root).unwrap();
        for folder in ["a", "b"] {
            let node = source.tree.children.iter_mut().find(|node| node.label == folder).unwrap();
            load_folder_node_entries(&root, node, &mut source.entries, &source.names).unwrap();
            for child in &mut node.children {
                load_folder_node_entries(&root, child, &mut source.entries, &source.names).unwrap();
            }
        }
        let key = source.entries[0].key.clone();
        fs::remove_file(root.join("a/first.model")).unwrap();
        assert!(source.remove_entry(&key, &[]));
        let a = &source.tree.children[0];
        assert!(a.entries_loaded && a.children_loaded && a.entries.is_empty());
        let nested = &source.tree.children[1].children[0];
        assert!(nested.entries_loaded && nested.children_loaded);
        assert_eq!(nested.entries, vec![0, 1]);
        assert!(source.entries[nested.entries[0]].display_path.ends_with("second.model"));
        assert!(source.entries[nested.entries[1]].display_path.ends_with("third.model"));
        let unopened = &source.tree.children[2];
        assert!(!unopened.entries_loaded && !unopened.children_loaded);
        assert!(!source.remove_entry(&key, &[]), "removing an absent tag is a no-op");
        assert_eq!(source.tree.children[1].children[0].entries, vec![0, 1]);
        fs::remove_dir_all(root).unwrap();
    }

    /// One tag in, one tag out, on an indexed loose folder: the full list stays
    /// in `natural_key` order, a replaced entry keeps its lazy slot (trees hold
    /// positions in that list), and the on-disk index matches a full rewrite.
    #[test]
    fn upserting_and_removing_an_entry_keeps_lists_and_index_consistent() {
        let root = temp_dir("upsert_entry");
        // The source's game names its index rows. A real game's rows are shared
        // with the user's own folders, so this test's are told apart by its
        // folder and removed by it.
        let game = GameId::Halo3.as_str();
        let check = unique_game("upsert_entry_check");
        fs::create_dir_all(root.join("objects")).unwrap();
        for name in ["a.model", "c.model"] {
            write_fake_tag(&root.join("objects").join(name), *b"hlmt");
        }
        let names = TagNameIndex::default();
        let scanned = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(game, &root, &scanned).unwrap();
        let mut source = loose_source(&root, Some(GameId::Halo3), scanned.clone(), scanned.clone());
        let lazy_c = source
            .entries
            .iter()
            .position(|e| e.display_path.ends_with("c.model"))
            .unwrap();

        // A new tag (sorted into the middle of the full list), a rewritten one
        // (replaced in place), and a deleted one.
        write_fake_tag(&root.join("objects/B.model"), *b"hlmt");
        write_fake_tag_with_padding(&root.join("objects/c.model"), *b"hlmt", 8);
        fs::remove_file(root.join("objects/a.model")).unwrap();
        let entry = |name: &str| {
            loose_file_entry(&root, &root.join("objects").join(name), &names)
                .unwrap()
                .unwrap()
        };
        source.upsert_entry(entry("B.model"), &[]);
        source.upsert_entry(entry("c.model"), &[]);
        let replaced_in_place = source.entries[lazy_c].display_path.ends_with("c.model")
            && source
                .entries
                .iter()
                .filter(|e| e.display_path.ends_with("c.model"))
                .count()
                == 1;
        // A removal compacts the lazy list and remaps the loaded tree's indices.
        source.remove_entry(&scanned[0].key, &[]);

        let after = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&check, &root, &after).unwrap();
        let indexed = load_entry_index(game, &root).unwrap();
        let rewritten = load_entry_index(&check, &root).unwrap();
        let refresh = refresh_entry_index(game, &root, &names).unwrap();

        crate::core::source::index::remove_test_index_source(game, &root);
        remove_test_index(&check);
        fs::remove_dir_all(&root).unwrap();

        let order: Vec<&str> = source
            .all_entries
            .iter()
            .map(|e| e.display_path.as_str())
            .collect();
        assert_eq!(
            order,
            ["objects\\B.model", "objects\\c.model"],
            "natural (case-insensitive) order"
        );
        assert!(replaced_in_place, "a replaced entry keeps its slot, once");
        let keys = |entries: &[TagEntry]| entries.iter().map(|e| e.key.clone()).collect::<Vec<_>>();
        assert_eq!(keys(&indexed), keys(&rewritten));
        // An upserted row carries no fingerprint, so the refresh reads those
        // tags (their references) again; it finds nothing to add or remove.
        assert!(refresh.updated > 0, "the upserted tags are read again");
        assert_eq!((refresh.added, refresh.removed), (0, 0), "the index already lists the disk");
    }

    /// Expanding a folder again after its tree was rebuilt reuses the entries
    /// the lazy list already has, instead of appending the same keys again.
    #[test]
    fn re_expanding_a_folder_does_not_duplicate_its_entries() {
        let root = temp_dir("reexpand");
        fs::create_dir_all(root.join("objects")).unwrap();
        write_fake_tag(&root.join("objects/a.model"), *b"hlmt");
        write_fake_tag(&root.join("objects/b.model"), *b"hlmt");
        let names = TagNameIndex::default();
        let mut entries = Vec::new();
        for _ in 0..2 {
            let mut tree = build_folder_directory_tree(&root).unwrap();
            let node = tree
                .children
                .iter_mut()
                .find(|node| node.label == "objects")
                .unwrap();
            load_folder_node_entries(&root, node, &mut entries, &names).unwrap();
            assert_eq!(node.entries.len(), 2);
        }
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(entries.len(), 2, "the second expansion added nothing");
    }

    /// A container's list is the full list and stays in `natural_key` order.
    /// Several insert paths used to re-sort by a case-sensitive comparison,
    /// which put "B" before "a" and broke `insert_entry_sorted` afterwards.
    #[test]
    fn a_containers_entries_stay_in_natural_order() {
        let entry = |name: &str| TagEntry {
            key: format!("ublock:{name}"),
            display_path: name.to_owned(),
            group_tag: 0,
            group_name: None,
            location: TagEntryLocation::LooseFile(PathBuf::from(name)),
        };
        let mut source = LoadedSourceData {
            source: TagSource::SingleFile {
                path: PathBuf::from("x"),
            },
            ..loose_source(
                Path::new("/unused"),
                None,
                vec![entry("a"), entry("c")],
                Vec::new(),
            )
        };
        source.upsert_entry(entry("B"), &[]);
        source.upsert_entry(entry("b2"), &[]);
        let order: Vec<&str> = source
            .entries
            .iter()
            .map(|e| e.display_path.as_str())
            .collect();
        assert_eq!(order, ["a", "B", "b2", "c"]);
    }

    /// Several entries upserted at once leave the lists and both trees as
    /// upserting each in turn does.
    #[test]
    fn upserting_entries_at_once_matches_one_at_a_time() {
        let entry = |name: &str| TagEntry {
            key: format!("ublock:{name}"),
            display_path: name.to_owned(),
            group_tag: u32::from_be_bytes(*b"hlmt"),
            group_name: Some("model".to_owned()),
            location: TagEntryLocation::LooseFile(PathBuf::from(name)),
        };
        let source = || LoadedSourceData {
            source: TagSource::SingleFile {
                path: PathBuf::from("x"),
            },
            ..loose_source(
                Path::new("/unused"),
                None,
                vec![entry("objects/a"), entry("objects/c")],
                Vec::new(),
            )
        };
        fn flatten(nodes: &[TagTreeNode], out: &mut Vec<(String, Vec<usize>)>) {
            for node in nodes {
                out.push((node.rel_path.to_string_lossy().into_owned(), node.entries.clone()));
                flatten(&node.children, out);
            }
        }
        let shape = |source: &LoadedSourceData| {
            let order: Vec<String> = source.entries.iter().map(|e| e.display_path.clone()).collect();
            let (mut tree, mut groups) = (Vec::new(), Vec::new());
            flatten(&source.tree.children, &mut tree);
            flatten(&source.group_tree.children, &mut groups);
            (order, source.tree.entries.clone(), tree, groups)
        };
        let added = [entry("objects/B"), entry("weapons/b2"), entry("objects/c")];
        let mut each = source();
        for entry in added.clone() {
            each.upsert_entry(entry, &[]);
        }
        let mut batch = source();
        batch.upsert_entries(added, &[]);
        assert_eq!(shape(&batch), shape(&each));
    }

    /// A tag that cannot be opened (locked by another program, or unreadable)
    /// is left out of a scan, and a refresh keeps the entry it already had
    /// rather than counting it deleted; it used to fail both outright.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_tag_is_skipped_not_fatal() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_dir("unreadable_tag");
        let game = unique_game("unreadable_tag");
        fs::create_dir_all(root.join("objects")).unwrap();
        write_fake_tag(&root.join("objects/a.model"), *b"hlmt");
        write_fake_tag(&root.join("objects/b.model"), *b"hlmt");
        let names = TagNameIndex::default();
        let before = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&game, &root, &before).unwrap();
        let locked = root.join("objects/b.model");
        // Rewritten, so the refresh has to read it, then made unreadable.
        write_fake_tag_with_padding(&locked, *b"hlmt", 4);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

        let scanned = scan_folder_subtree_entries(&root, Path::new(""), &names);
        let refreshed = refresh_entry_index(&game, &root, &names);

        fs::set_permissions(&locked, fs::Permissions::from_mode(0o644)).unwrap();
        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();
        let scanned = scanned.expect("the scan survives one unreadable tag");
        assert_eq!(scanned.len(), 1);
        let refreshed = refreshed.expect("so does the refresh");
        assert_eq!(refreshed.entries.len(), 2, "the known tag keeps its entry while it can't be read");
        assert_eq!(refreshed.removed, 0);
    }

    /// A refresh names what changed, so only those tags are rewritten: the
    /// rows it writes leave the index exactly as a full rewrite would, and
    /// references are saved per tag only where a reference index exists.
    #[test]
    fn a_refresh_reports_and_persists_only_what_changed() {
        let root = temp_dir("refresh_changes");
        let game = unique_game("refresh_changes");
        let check = unique_game("refresh_changes_check");
        fs::create_dir_all(root.join("objects")).unwrap();
        for name in ["a.model", "b.model", "c.model"] {
            write_fake_tag(&root.join("objects").join(name), *b"hlmt");
        }
        let names = TagNameIndex::default();
        let before = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&game, &root, &before).unwrap();
        let key = |name: &str| {
            before
                .iter()
                .find(|e| e.display_path.ends_with(name))
                .unwrap()
                .key
                .clone()
        };

        write_fake_tag_with_padding(&root.join("objects/b.model"), *b"hlmt", 8);
        fs::remove_file(root.join("objects/c.model")).unwrap();
        write_fake_tag(&root.join("objects/d.model"), *b"hlmt");
        let refresh = refresh_entry_index(&game, &root, &names).unwrap();
        let mut touched: Vec<String> = refresh
            .touched
            .iter()
            .map(|e| e.display_path.clone())
            .collect();
        touched.sort();

        // Row by row, as the refresh worker writes them.
        for gone in &refresh.removed_keys {
            delete_entry_index_row(&game, &root, gone).unwrap();
        }
        for entry in &refresh.touched {
            upsert_entry_index_row(&game, &root, entry).unwrap();
        }
        let after = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&check, &root, &after).unwrap();
        let patched = load_entry_index(&game, &root).unwrap();
        let rewritten = load_entry_index(&check, &root).unwrap();
        let no_reference_index =
            save_tag_dependencies(&game, &root, &key("a.model"), Some(&[])).unwrap();

        remove_test_index(&game);
        remove_test_index(&check);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(touched, ["objects\\b.model", "objects\\d.model"]);
        assert_eq!(refresh.removed_keys, [key("c.model")]);
        let keys = |entries: &[TagEntry]| entries.iter().map(|e| e.key.clone()).collect::<Vec<_>>();
        assert_eq!(keys(&patched), keys(&rewritten));
        assert!(
            !no_reference_index,
            "no reference index here, so none is started"
        );
    }

    /// One row that names no file must not cost the whole index: the loader
    /// used to return nothing at all, so every other tag was re-probed and the
    /// reference index was lost with it.
    #[test]
    fn an_index_row_without_a_file_key_is_skipped_not_fatal() {
        let root = temp_dir("index_bad_row");
        let game = unique_game("index_bad_row");
        fs::create_dir_all(root.join("objects")).unwrap();
        write_fake_tag(&root.join("objects/a.model"), *b"hlmt");
        let names = TagNameIndex::default();
        let entries = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&game, &root, &entries).unwrap();
        // What New Tag and Blam Import used to register.
        let mut bare = entries[0].clone();
        bare.key = "objects/b.model".to_owned();
        bare.display_path = "objects\\b.model".to_owned();
        assert!(upsert_entry_index_row(&game, &root, &bare).unwrap());

        let loaded = load_entry_index(&game, &root);

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();
        let loaded = loaded.expect("the good rows must still load");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].key, entries[0].key);
    }

    /// With no index for the folder yet, a lone row would load back as a
    /// complete one-tag index, so the upsert must not create one.
    #[test]
    fn entry_index_upsert_never_creates_an_index() {
        let root = temp_dir("index_upsert_absent");
        let game = unique_game("index_upsert_absent");
        fs::create_dir_all(root.join("objects")).unwrap();
        write_fake_tag(&root.join("objects/a.model"), *b"hlmt");
        let names = TagNameIndex::default();
        let entries = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();

        let written = upsert_entry_index_row(&game, &root, &entries[0]).unwrap();
        let loaded = load_entry_index(&game, &root);

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert!(!written);
        assert!(loaded.is_none());
    }

    #[test]

    fn sqlite_entry_index_keeps_multiple_roots_for_same_game() {
        let root_a = temp_dir("sqlite_multi_root_a");
        let root_b = temp_dir("sqlite_multi_root_b");
        let game = unique_game("sqlite_multi_root");
        fs::create_dir_all(root_a.join("objects")).unwrap();
        fs::create_dir_all(root_b.join("levels")).unwrap();
        write_fake_tag(&root_a.join("objects/a.model"), *b"hlmt");
        write_fake_tag(&root_b.join("levels/b.scenario"), *b"scnr");
        let names = TagNameIndex::default();
        let entries_a = scan_folder_subtree_entries(&root_a, Path::new(""), &names).unwrap();
        let entries_b = scan_folder_subtree_entries(&root_b, Path::new(""), &names).unwrap();

        save_entry_index(&game, &root_a, &entries_a).unwrap();
        save_entry_index(&game, &root_b, &entries_b).unwrap();
        let loaded_a = load_entry_index(&game, &root_a).unwrap();
        let loaded_b = load_entry_index(&game, &root_b).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root_a).unwrap();
        fs::remove_dir_all(&root_b).unwrap();

        assert_eq!(loaded_a.len(), 1);
        assert_eq!(loaded_a[0].display_path, "objects\\a.model");
        assert_eq!(loaded_b.len(), 1);
        assert_eq!(loaded_b[0].display_path, "levels\\b.scenario");
    }

    #[test]
    fn sqlite_reverse_dependency_index_round_trips_empty_and_targeted_dependencies() {
        let root = temp_dir("sqlite_reverse");
        let game = unique_game("sqlite_reverse");
        fs::create_dir_all(root.join("objects")).unwrap();
        let tag_key = file_entry_key(&root.join("objects/a.model"));
        let empty_key = file_entry_key(&root.join("objects/empty.model"));
        let mut index = ReverseDependencyIndex::default();
        index.set_tag_dependencies(
            tag_key.clone(),
            vec![DependencyRef {
                group_tag: u32::from_be_bytes(*b"bitm"),
                rel_path: "objects\\tex".to_owned(),
            }],
        );
        index.set_tag_dependencies(empty_key.clone(), Vec::new());

        save_reverse_dependency_index(&game, &root, &index).unwrap();
        let loaded = load_reverse_dependency_index(&game, &root).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded.dependencies_of(&empty_key), &[]);
        assert_eq!(
            loaded.dependents_for(u32::from_be_bytes(*b"bitm"), "objects\\tex"),
            &[tag_key]
        );
    }

    /// Deleting one tag takes its references out of the saved reverse index,
    /// so the next launch does not load it back as a referrer.
    #[test]
    fn deleting_a_tags_row_removes_its_saved_references() {
        let root = temp_dir("delete_row_references");
        let game = unique_game("delete_row_references");
        fs::create_dir_all(root.join("objects")).unwrap();
        let tag_key = file_entry_key(&root.join("objects/a.model"));
        let mut index = ReverseDependencyIndex::default();
        index.set_tag_dependencies(
            tag_key.clone(),
            vec![DependencyRef {
                group_tag: u32::from_be_bytes(*b"bitm"),
                rel_path: "objects\\tex".to_owned(),
            }],
        );
        // A second tag keeps the index non-empty once the first is gone.
        let kept_key = file_entry_key(&root.join("objects/b.model"));
        index.set_tag_dependencies(kept_key.clone(), Vec::new());
        save_reverse_dependency_index(&game, &root, &index).unwrap();

        let deleted = delete_entry_index_row(&game, &root, &tag_key).unwrap();
        let loaded = load_reverse_dependency_index(&game, &root);

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert!(deleted, "the folder has an index, so the row delete ran");
        let loaded = loaded.expect("the reverse index is still there");
        assert_eq!(loaded.dependencies_of(&kept_key), &[], "the other tag is untouched");
        assert_eq!(loaded.len(), 1, "only the other tag is indexed");
        assert!(
            loaded
                .dependents_for(u32::from_be_bytes(*b"bitm"), "objects\\tex")
                .is_empty(),
            "the deleted tag still refers to what it pointed at"
        );
    }

    #[test]
    fn probes_classic_h2_group_from_reversed_header() {
        let root = temp_dir("classic_h2_probe");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("brute.mode");
        let mut bytes = [0u8; 64];
        bytes[36..40].copy_from_slice(b"edom");
        bytes[60..64].copy_from_slice(b"!MLB");
        fs::write(&path, bytes).unwrap();

        assert_eq!(
            probe_tag_group(&path).unwrap(),
            Some(u32::from_be_bytes(*b"mode"))
        );

        fs::remove_dir_all(&root).unwrap();
    }

    fn write_fake_halo5_tag(path: &Path, version: u32) {
        let mut bytes = [0u8; 64];
        bytes[..4].copy_from_slice(b"ucsh");
        bytes[4..8].copy_from_slice(&version.to_le_bytes());
        fs::write(path, bytes).unwrap();
    }

    /// Each of these means something else in the shared index, and the source's
    /// index is what names references and labels as well as entries.
    #[test]
    fn a_halo5_folder_names_groups_from_halo5() {
        let root = temp_dir("halo5_folder");
        fs::create_dir_all(root.join("objects")).unwrap();
        let shared = TagNameIndex::load_from_definitions(&locate_definitions_root());
        let files = [
            ("grip.weapon_attachment", b"weat", "weapon_attachment"),
            ("hud.wpf_font", b"font", "wpf_font"),
            ("smoke.particle_model", b"pmdf", "particle_model"),
        ];
        for (file, ..) in files {
            write_fake_halo5_tag(&root.join("objects").join(file), 27);
        }

        let loaded = load_folder(&root, &shared, &locate_definitions_root(), &[]).unwrap();

        for (file, group, name) in files {
            let path = root.join("objects").join(file);
            assert_eq!(loaded.names.name_for(u32::from_be_bytes(*group)), Some(name));
            let entry = loose_file_entry(&root, &path, &loaded.names).unwrap().unwrap();
            assert_eq!(entry.group_tag, u32::from_be_bytes(*group), "{file}");
            assert_eq!(entry.group_name.as_deref(), Some(name), "{file}");
            assert_eq!(entry.display_path, format!("objects\\{file}"));
        }
        assert_eq!(
            loaded.names.group_tag_for("particle_model"),
            Some(u32::from_be_bytes(*b"pmdf"))
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_folder_of_other_tags_keeps_the_shared_names() {
        let root = temp_dir("not_halo5_folder");
        fs::create_dir_all(&root).unwrap();
        write_fake_tag(&root.join("grunt.biped"), *b"bipd");
        let shared = TagNameIndex::load_from_definitions(&locate_definitions_root());

        let loaded = load_folder(&root, &shared, &locate_definitions_root(), &[]).unwrap();

        assert_eq!(
            loaded.names.name_for(u32::from_be_bytes(*b"weat")),
            Some("weather_system")
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_ucsh_file_that_is_not_a_known_halo5_tag_is_not_listed() {
        let root = temp_dir("halo5_probe_skip");
        fs::create_dir_all(&root).unwrap();
        let unknown_group = root.join("grunt.not_a_group");
        write_fake_halo5_tag(&unknown_group, 27);
        let other_version = root.join("grunt.biped");
        write_fake_halo5_tag(&other_version, 28);

        assert_eq!(probe_tag_group(&unknown_group).unwrap(), None);
        assert_eq!(probe_tag_group(&other_version).unwrap(), None);

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn probes_classic_ce_group_from_big_endian_header() {
        let root = temp_dir("classic_ce_probe");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("cyborg.gbxmodel");
        let mut bytes = [0u8; 64];
        bytes[36..40].copy_from_slice(b"mod2");
        bytes[60..64].copy_from_slice(b"blam");
        fs::write(&path, bytes).unwrap();

        assert_eq!(
            probe_tag_group(&path).unwrap(),
            Some(u32::from_be_bytes(*b"mod2"))
        );

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn load_folder_descends_into_ek_tags_root() {
        let root = temp_dir("h4ek");
        let ek_root = root.join("H4EK");
        fs::create_dir_all(ek_root.join("tags/objects/vehicles")).unwrap();
        fs::create_dir_all(ek_root.join("data/objects/vehicles")).unwrap();
        write_fake_tag(
            &ek_root.join("tags/objects/vehicles/warthog.model"),
            *b"hlmt",
        );
        write_fake_tag(
            &ek_root.join("data/objects/vehicles/not_in_tags.model"),
            *b"hlmt",
        );

        let loaded = load_folder(
            &ek_root,
            &TagNameIndex::default(),
            &root.join("definitions"),
            &[],
        )
        .unwrap();
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(loaded.label, "H4EK/tags (halo4_mcc)");
        assert!(loaded.entries.is_empty());
        assert_eq!(loaded.tree.children[0].label, "objects");
        assert_eq!(loaded.tree.children[0].rel_path, PathBuf::from("objects"));
        assert!(loaded.tree.children[0].children.is_empty());
        assert!(!loaded.tree.children[0].children_loaded);
        assert!(!loaded.tree.children[0].entries_loaded);
        match loaded.source {
            TagSource::LooseFolder { root, .. } => assert!(root.ends_with("tags")),
            _ => panic!("expected loose folder source"),
        }
    }

    #[test]
    fn lazy_folder_node_loads_only_direct_tag_files() {
        let root = temp_dir("lazy_node");
        fs::create_dir_all(root.join("objects/vehicles/child")).unwrap();
        write_fake_tag(&root.join("objects/vehicles/warthog.model"), *b"hlmt");
        write_fake_tag(&root.join("objects/vehicles/child/child.model"), *b"hlmt");

        let mut tree = build_folder_directory_tree(&root).unwrap();
        let mut entries = Vec::new();
        let objects = &mut tree.children[0];
        load_folder_node_entries(&root, objects, &mut entries, &TagNameIndex::default()).unwrap();
        let vehicles = &mut objects.children[0];
        load_folder_node_entries(&root, vehicles, &mut entries, &TagNameIndex::default()).unwrap();
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].display_path, "objects\\vehicles\\warthog.model");
        assert!(vehicles.entries_loaded);
    }

    #[test]
    fn subtree_scan_finds_nested_tag_files_for_folder_export() {
        let root = temp_dir("subtree_export");
        fs::create_dir_all(root.join("objects/vehicles/child")).unwrap();
        fs::create_dir_all(root.join("objects/characters")).unwrap();
        write_fake_tag(&root.join("objects/vehicles/warthog.model"), *b"hlmt");
        write_fake_tag(&root.join("objects/vehicles/child/child.model"), *b"hlmt");
        write_fake_tag(&root.join("objects/characters/spartan.model"), *b"hlmt");

        let entries = scan_folder_subtree_entries(
            &root,
            Path::new("objects/vehicles"),
            &TagNameIndex::default(),
        )
        .unwrap();
        fs::remove_dir_all(&root).unwrap();

        let display_paths = entries
            .into_iter()
            .map(|entry| entry.display_path)
            .collect::<Vec<_>>();
        assert_eq!(
            display_paths,
            vec![
                "objects\\vehicles\\child\\child.model",
                "objects\\vehicles\\warthog.model",
            ]
        );
    }

    #[test]
    fn ek_root_without_tags_folder_errors_without_deep_search() {
        let root = temp_dir("missing_tags");
        let ek_root = root.join("HREK");
        fs::create_dir_all(ek_root.join("data/tags")).unwrap();

        let error = resolve_folder_root(&ek_root, &[]).unwrap_err().to_string();
        fs::remove_dir_all(&root).unwrap();

        assert!(error.contains("expected tags folder was missing"));
        assert!(error.contains("HREK"));
    }

    /// A kit keeping a second tags folder beside the stock one opens that
    /// folder when it (or a folder in it) is picked. Picking the root, the
    /// stock tags folder, or the data folder still opens the stock `tags`.
    #[test]
    fn another_tags_folder_under_an_ek_root_opens_itself() {
        let root = temp_dir("other_tags_folder");
        let ek_root = root.join("H2EK");
        for folder in ["tags", "tags_moda/objects", "data", "data_moda"] {
            fs::create_dir_all(ek_root.join(folder)).unwrap();
        }
        let scan = |selected: &Path| resolve_folder_root(selected, &[]).unwrap().scan_root;

        let other = scan(&ek_root.join("tags_moda"));
        let inside = scan(&ek_root.join("tags_moda/objects"));
        let stock = scan(&ek_root);
        let from_data = scan(&ek_root.join("data_moda"));
        let label = resolve_folder_root(&ek_root, &[]).unwrap().label;
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(other, ek_root.join("tags_moda"));
        assert_eq!(inside, ek_root.join("tags_moda"));
        assert_eq!(stock, ek_root.join("tags"));
        assert_eq!(from_data, ek_root.join("tags"));
        assert_eq!(label, "H2EK/tags (halo2_mcc)");
    }

    #[test]
    fn detects_supported_ek_games_from_root_or_tags_folder() {
        assert_eq!(detect_ek_game(&PathBuf::from("HCEEK")), Some(GameId::HaloCe));
        assert_eq!(
            detect_ek_game(&PathBuf::from("H1EK").join("tags")),
            Some(GameId::HaloCe)
        );
        assert_eq!(
            detect_ek_game(&PathBuf::from("H2EK").join("tags")),
            Some(GameId::Halo2)
        );
        assert_eq!(
            detect_ek_game(&PathBuf::from("HREK")),
            Some(GameId::HaloReach)
        );
        assert_eq!(
            detect_ek_game(&PathBuf::from("H4EK").join("tags")),
            Some(GameId::Halo4)
        );
        assert_eq!(
            detect_ek_game(&PathBuf::from("H3ODSTEK").join("tags")),
            Some(GameId::Halo3Odst)
        );
        assert_eq!(
            detect_ek_game(&PathBuf::from("H3EK").join("tags")),
            Some(GameId::Halo3)
        );
    }

    #[test]
    fn custom_ek_alias_detects_root_folder() {
        let root = temp_dir("custom_ek_alias_root");
        let ek_root = root.join("h2rek");
        fs::create_dir_all(ek_root.join("tags/objects")).unwrap();
        let aliases = vec![EkFolderAlias {
            folder_name: "h2rek".to_owned(),
            game: "halo2_mcc".to_owned(),
        }];

        let info = resolve_folder_root(&ek_root, &aliases).unwrap();
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(info.game, Some(GameId::Halo2));
        assert!(info.scan_root.ends_with("tags"));
        assert_eq!(info.label, "h2rek/tags (halo2_mcc)");
    }

    #[test]
    fn custom_ek_alias_detects_tags_folder() {
        let root = temp_dir("custom_ek_alias_tags");
        let tags_root = root.join("h2rek").join("tags");
        fs::create_dir_all(tags_root.join("objects")).unwrap();
        let aliases = vec![EkFolderAlias {
            folder_name: "h2rek".to_owned(),
            game: "halo2_mcc".to_owned(),
        }];

        let info = resolve_folder_root(&tags_root, &aliases).unwrap();
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(info.game, Some(GameId::Halo2));
        assert!(info.scan_root.ends_with("tags"));
        assert_eq!(info.label, "tags (halo2_mcc)");
    }

    #[test]
    fn built_in_ek_name_takes_precedence_over_alias() {
        let path = PathBuf::from("H2EK").join("tags");
        let aliases = vec![EkFolderAlias {
            folder_name: "H2EK".to_owned(),
            game: "halo3_mcc".to_owned(),
        }];

        let detected = detect_ek_root_with_aliases(&path, &aliases).map(|(_, game)| game);

        assert_eq!(detected, Some(GameId::Halo2));
    }

    /// Monolithic cache names and container logical paths carry no extension,
    /// so a dot in them is part of the name. Real tags with dots exist in
    /// every game (sixteen in Halo 3 alone).
    #[test]
    fn a_dot_in_an_extensionless_name_is_kept() {
        let names = TagNameIndex::default();
        let snd = u32::from_be_bytes(*b"snd!");
        let bitm = u32::from_be_bytes(*b"bitm");
        assert_eq!(
            display_str_with_friendly_extension(
                "sound\\levels\\dlc\\descent\\scarab_factory\\piston_close2.l",
                snd,
                &names,
            ),
            "sound\\levels\\dlc\\descent\\scarab_factory\\piston_close2.l.sound"
        );
        assert_eq!(
            display_str_with_friendly_extension("levels\\v1.2\\bitmaps\\rock", bitm, &names),
            "levels\\v1.2\\bitmaps\\rock.bitmap"
        );
        // A name that already ends in this group's extension keeps it once.
        assert_eq!(
            display_str_with_friendly_extension("a\\b\\piston_close2.l.sound", snd, &names),
            "a\\b\\piston_close2.l.sound"
        );
    }

    /// A tag file's own extension is replaced, but a dot in a folder is not one.
    #[test]
    fn only_a_files_own_extension_is_replaced() {
        let names = TagNameIndex::default();
        let bitm = u32::from_be_bytes(*b"bitm");
        let snd = u32::from_be_bytes(*b"snd!");
        assert_eq!(
            display_path_with_friendly_extension(
                Path::new("levels/v1.2/bitmaps/rock.bitmap"),
                bitm,
                &names
            ),
            "levels\\v1.2\\bitmaps\\rock.bitmap"
        );
        assert_eq!(
            display_path_with_friendly_extension(Path::new("a/piston_close2.l.sound"), snd, &names),
            "a\\piston_close2.l.sound"
        );
    }

    /// Before definitions load, `bloc` used to display as `device_control`;
    /// it is `crate` in every game that has it, and the engine's table says so.
    #[test]
    fn a_crate_displays_as_a_crate_without_definitions() {
        let names = TagNameIndex::default();
        let bloc = u32::from_be_bytes(*b"bloc");
        let ctrl = u32::from_be_bytes(*b"ctrl");
        assert_eq!(
            display_str_with_friendly_extension("objects\\x\\crate1", bloc, &names),
            "objects\\x\\crate1.crate"
        );
        assert_eq!(
            display_str_with_friendly_extension("objects\\x\\switch", ctrl, &names),
            "objects\\x\\switch.device_control"
        );
    }

    #[test]
    fn rewrites_short_cache_suffixes_to_foundation_names() {
        let names = TagNameIndex::default();
        let cases = [
            (
                b"bipd",
                "objects\\characters\\spartans\\spartans.bipd",
                "objects\\characters\\spartans\\spartans.biped",
            ),
            (
                b"coll",
                "objects\\characters\\spartans\\spartans.coll",
                "objects\\characters\\spartans\\spartans.collision_model",
            ),
            (
                b"phmo",
                "objects\\characters\\spartans\\spartans.phmo",
                "objects\\characters\\spartans\\spartans.physics_model",
            ),
            (
                b"jmad",
                "objects\\characters\\spartans\\spartans.jmad",
                "objects\\characters\\spartans\\spartans.model_animation_graph",
            ),
            (
                b"impo",
                "objects\\characters\\spartans\\spartans.impo",
                "objects\\characters\\spartans\\spartans.imposter_model",
            ),
            (
                b"frms",
                "objects\\characters\\spartans\\spartans.frms",
                "objects\\characters\\spartans\\spartans.frame_event_list",
            ),
        ];

        for (group, input, expected) in cases {
            let group_tag = u32::from_be_bytes(*group);
            assert_eq!(
                display_str_with_friendly_extension(input, group_tag, &names),
                expected
            );
        }
    }

    /// Saving a tag into a loose folder must not unload the folders the user
    /// has open: the tag joins its loaded folder in sorted order, and a new
    /// folder appears beside its siblings, still unloaded.
    #[test]
    fn an_upserted_loose_tag_joins_its_loaded_folder_without_unloading_the_tree() {
        let root = PathBuf::from("kit").join("tags");
        let entry = |key: &str, rel: &str| TagEntry {
            key: key.into(),
            display_path: rel.replace('/', "\\"),
            group_tag: u32::from_be_bytes(*b"weap"),
            group_name: None,
            location: TagEntryLocation::LooseFile(root.join(rel)),
        };
        let mut weapons = build_folder_node(PathBuf::from("objects").join("weapons"));
        weapons.children_loaded = true;
        weapons.entries_loaded = true;
        weapons.entries = vec![0];
        let mut objects = build_folder_node(PathBuf::from("objects"));
        objects.children_loaded = true;
        objects.entries_loaded = true;
        objects.children = vec![weapons];
        let mut tree = TagTree { children: vec![objects], entries: Vec::new() };
        let mut entries = vec![entry("b", "objects/weapons/b.weapon")];

        entries.push(entry("a", "objects/weapons/a.weapon"));
        insert_loaded_folder_entry(&mut tree, &root, &entries, 1);
        let objects = &tree.children[0];
        assert!(objects.children_loaded && objects.entries_loaded);
        assert_eq!(objects.children[0].entries, vec![1, 0], "sorted, nothing unloaded");

        // Again for the same slot: already listed, so not listed twice.
        insert_loaded_folder_entry(&mut tree, &root, &entries, 1);
        assert_eq!(tree.children[0].children[0].entries, vec![1, 0]);

        entries.push(entry("c", "objects/vehicles/c.weapon"));
        insert_loaded_folder_entry(&mut tree, &root, &entries, 2);
        let labels: Vec<_> = tree.children[0].children.iter().map(|node| node.label.as_str()).collect();
        assert_eq!(labels, ["vehicles", "weapons"]);
        assert!(!tree.children[0].children[0].entries_loaded, "loaded when first expanded");
        assert_eq!(tree.children[0].children[1].entries, vec![1, 0]);
    }

    #[test]
    fn builds_hierarchical_tree_from_display_paths() {
        let entries = vec![
            TagEntry {
                key: "a".into(),
                display_path: "objects\\test\\a.biped".into(),
                group_tag: u32::from_be_bytes(*b"bipd"),
                group_name: None,
                location: TagEntryLocation::LooseFile(PathBuf::from("a")),
            },
            TagEntry {
                key: "b".into(),
                display_path: "objects\\test\\b.model".into(),
                group_tag: u32::from_be_bytes(*b"hlmt"),
                group_name: None,
                location: TagEntryLocation::LooseFile(PathBuf::from("b")),
            },
        ];
        let tree = build_tree(&entries);
        assert_eq!(tree.children[0].label, "objects");
        assert_eq!(tree.children[0].children[0].label, "test");
        assert_eq!(tree.children[0].children[0].entries, vec![0, 1]);
    }

    #[test]
    fn folder_tree_starts_beneath_the_opened_folder_and_keeps_full_paths() {
        let entries = vec![
            folder_entry("direct", "objects\\characters\\brute\\brute.biped"),
            folder_entry("nested", "objects\\characters\\brute\\bitmaps\\brute.bitmap"),
            folder_entry("outside", "objects\\characters\\elite\\elite.biped"),
        ];

        let tree = build_tree_beneath(&entries, Path::new("objects/characters/brute"));

        assert_eq!(tree.entries, vec![0]);
        assert_eq!(tree.children.len(), 1);
        assert_eq!(tree.children[0].label, "bitmaps");
        assert_eq!(
            tree.children[0].rel_path,
            PathBuf::from("objects/characters/brute/bitmaps")
        );
        assert_eq!(tree.children[0].entries, vec![1]);
    }

    #[test]
    fn folder_group_tree_keeps_indices_into_the_shared_entry_set() {
        let entries = vec![
            folder_entry("outside", "objects\\characters\\elite\\elite.model"),
            folder_entry("inside", "objects\\characters\\brute\\brute.model"),
        ];

        let tree = build_group_tree_beneath(&entries, Path::new("objects/characters/brute"));

        assert_eq!(tree.children.len(), 1);
        assert_eq!(tree.children[0].entries, vec![1]);
        assert!(entry_is_beneath_folder(
            &entries[1],
            Path::new("OBJECTS/CHARACTERS/BRUTE")
        ));
        assert!(!entry_is_beneath_folder(
            &entries[0],
            Path::new("objects/characters/brute")
        ));
    }

    fn folder_entry(key: &str, display_path: &str) -> TagEntry {
        TagEntry {
            key: key.into(),
            display_path: display_path.into(),
            group_tag: u32::from_be_bytes(*b"hlmt"),
            group_name: None,
            location: TagEntryLocation::LooseFile(PathBuf::from(key)),
        }
    }

    fn child<'a>(node: &'a TagTreeNode, label: &str) -> &'a TagTreeNode {
        node.children
            .iter()
            .find(|child| child.label == label)
            .unwrap_or_else(|| panic!("no child {label:?}"))
    }

    fn root_child<'a>(tree: &'a TagTree, label: &str) -> &'a TagTreeNode {
        tree.children
            .iter()
            .find(|child| child.label == label)
            .unwrap_or_else(|| panic!("no root child {label:?}"))
    }

    /// A pak's directory index cannot encode a directory with no file beneath
    /// it, so a folder the user made has to be carried by the tree until a tag
    /// lands in it. Without this it vanishes the moment it is created.
    #[test]
    fn a_seeded_folder_appears_even_though_no_entry_reaches_it() {
        let entries = vec![folder_entry("a", "objects\\characters\\a.model")];
        let tree = build_tree_with_folders(&entries, &["objects\\vehicles\\warthog".to_owned()]);

        let objects = root_child(&tree, "objects");
        let vehicles = child(objects, "vehicles");
        let warthog = child(vehicles, "warthog");
        assert!(warthog.entries.is_empty());
        assert!(warthog.children.is_empty());
        // The deletable-folder rule the browser draws with.
        assert!(warthog.pending);
        // `objects` already existed, so seeding through it must not claim it.
        assert!(!objects.pending);
        // An intermediate the seed did create is pending, but it has a child, so
        // it is not offered for deletion until the leaf goes first.
        assert!(vehicles.pending);
        assert!(!vehicles.children.is_empty());
    }

    /// Re-seeding a folder a tag has since landed in must not produce a second
    /// node beside the real one, and must not relabel the real one as pending.
    #[test]
    fn seeding_a_folder_that_now_holds_a_tag_is_a_no_op() {
        let entries = vec![folder_entry("a", "objects\\vehicles\\warthog\\a.model")];
        let tree = build_tree_with_folders(&entries, &["objects\\vehicles\\warthog".to_owned()]);

        let vehicles = child(root_child(&tree, "objects"), "vehicles");
        assert_eq!(vehicles.children.len(), 1, "no duplicate warthog node");
        let warthog = child(vehicles, "warthog");
        assert_eq!(warthog.entries, vec![0]);
        assert!(!warthog.pending, "a folder a tag reached is not pending");
    }

    /// `build_tree` is the same code path with an empty seed list, so nothing
    /// that does not opt in can acquire a pending node.
    #[test]
    fn build_tree_seeds_nothing_and_marks_nothing_pending() {
        let entries = vec![folder_entry("a", "objects\\characters\\a.model")];
        let tree = build_tree(&entries);
        let objects = root_child(&tree, "objects");
        assert!(!objects.pending);
        assert!(!child(objects, "characters").pending);
        assert_eq!(objects.children.len(), 1);
    }

    #[test]
    fn builds_group_tree_from_entries() {
        let entries = vec![
            TagEntry {
                key: "a".into(),
                display_path: "objects\\test\\a.biped".into(),
                group_tag: u32::from_be_bytes(*b"bipd"),
                group_name: Some("biped".into()),
                location: TagEntryLocation::LooseFile(PathBuf::from("a")),
            },
            TagEntry {
                key: "b".into(),
                display_path: "objects\\test\\b2.biped".into(),
                group_tag: u32::from_be_bytes(*b"bipd"),
                group_name: Some("biped".into()),
                location: TagEntryLocation::LooseFile(PathBuf::from("b")),
            },
            TagEntry {
                key: "c".into(),
                display_path: "objects\\test\\c.render_model".into(),
                group_tag: u32::from_be_bytes(*b"mode"),
                group_name: Some("render_model".into()),
                location: TagEntryLocation::LooseFile(PathBuf::from("c")),
            },
        ];
        let tree = build_group_tree(&entries);
        assert_eq!(tree.children.len(), 2);
        assert_eq!(tree.children[0].label, "biped bipd");
        assert_eq!(tree.children[0].entries, vec![0, 1]);
    }

    #[test]
    fn group_tree_uses_friendly_fallback_when_name_is_fourcc() {
        let entries = vec![TagEntry {
            key: "a".into(),
            display_path: "objects\\test\\a.weapon".into(),
            group_tag: u32::from_be_bytes(*b"weap"),
            group_name: Some("weap".into()),
            location: TagEntryLocation::LooseFile(PathBuf::from("a")),
        }];

        let tree = build_group_tree(&entries);

        assert_eq!(tree.children[0].label, "weapon weap");
    }
}
