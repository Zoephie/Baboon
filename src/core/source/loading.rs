//! Tag source loading and source-aware tag reads.

use crate::core::format::TagNameIndexExt as _;
use super::*;
use blam_tags::tag_files::tag_files_sync::TagFileStamp;
use blam_tags::tag_files::{TagFileName, TagFilesBackend};
use blam_tags::{MountId, OpenTags, TagKey, TagLoadError, TagStore, TagVersion};
use blam_tags::tag_file_backends::single_tag_file_backend;
use blam_tags::tag_file_backends::tag_files_scan::skippable_io_error;
pub use blam_tags::tag_file_backends::single_tag_file_backend::{normalize_blob_index_path, path_on_root, path_spelled_on_disk};
use blam_tags::tag_file_backends::tag_files_iostore::{AddedContainer, ContainerTag, MountedContainerSet, mount_container_set};
pub use blam_tags::tag_file_backends::tag_files_iostore::{
    find_paks_dir, install_root_for_paks, mount_order, mounted_containers_at, read_shipped_entry,
    read_shipped_entry_bytes, reopen_container_archive, utocs_under,
};

/// Loads one self-describing non-classic tag, which the source opens with.
/// Classic tags intentionally require folder loading so their game layout is known.
pub fn load_single_file(path: PathBuf, names: &TagNameIndex) -> Result<LoadedSourceData> {
    let (tag, stamp) =
        read_single_file(&path).with_context(|| format!("failed to load {}", path.display()))?;
    let group_tag = tag.group().tag;
    // The source keeps this index, so a Halo 5 tag's own names go first.
    let halo5_first = tag.is_halo5().then(|| names.halo5_first());
    let names = halo5_first.as_ref().unwrap_or(names);
    let group_name = crate::core::source::indexed_group_name(names, group_tag);
    let file_name = path
        .file_name()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("loaded tag"));
    let display_path = display_path_with_friendly_extension(&file_name, group_tag, names);
    let key = file_entry_key(&path);
    let entry = TagEntry {
        key: key.clone(),
        display_path: display_path.clone(),
        group_tag,
        group_name,
        location: TagEntryLocation::LooseFile(path.clone()),
    };
    let source = TagSource::SingleFile { path };
    let tags = store::tag_kit(&source, crate::core::bundled::definitions_root());
    let read = TagHandle { tag: Arc::new(tag), key: store::tag_key(&tags, &entry), version: TagVersion::File(stamp) };
    // What the tag's previews ask for next is the tag it opened with.
    store::instances().offer(&read);
    let entries = vec![entry];
    Ok(LoadedSourceData {
        label: display_path,
        source,
        tags,
        names: names.clone(),
        game: None,
        tree: build_tree(&entries),
        group_tree: build_group_tree(&entries),
        all_entries: Vec::new().into(),
        reverse_dependencies: None,
        entries: entries.into(),
        initial_tag: Some((key, read)),
        key_hints: Default::default(),
        complete_scan: false,
        chosen_kit_layout: None,
        notices: SourceNotices::default(),
    })
}

/// Resolves an editing-kit tags root and prepares lazy folder browsing.
/// A saved full index may populate `all_entries`, but `entries` remains lazy and
/// is filled only as browser folders are expanded.
pub fn load_folder(
    selected_root: &Path,
    fallback_names: &TagNameIndex,
    definitions_root: &Path,
    aliases: &[EkFolderAlias],
) -> Result<LoadedSourceData> {
    let info = resolve_folder_root(selected_root, aliases)?;
    load_resolved_folder(
        info.scan_root,
        info.label,
        info.game,
        fallback_names,
        definitions_root,
    )
}

/// Loads an explicitly typed editing-kit layout. Custom profile roots cannot be
/// identified reliably from their folder names, so the Settings-selected engine
/// is authoritative while the ordinary Open Folder path keeps auto-detection.
pub fn load_editing_kit_layout(
    tags_root: PathBuf,
    label: String,
    game: GameId,
    fallback_names: &TagNameIndex,
    definitions_root: &Path,
) -> Result<LoadedSourceData> {
    load_resolved_folder(
        tags_root,
        label,
        Some(game),
        fallback_names,
        definitions_root,
    )
}

fn load_resolved_folder(
    scan_root: PathBuf,
    label: String,
    game: Option<GameId>,
    fallback_names: &TagNameIndex,
    definitions_root: &Path,
) -> Result<LoadedSourceData> {
    let notices = SourceNotices::default();
    let names = game
        .and_then(|g| match TagNameIndex::load_game(definitions_root, g) {
            Ok(names) => Some(names),
            // A known game falls back to every game's names, which can give
            // its tags another game's extensions: say so.
            Err(error) => {
                notices.push(format!(
                    "Could not read the {} group names from {} ({error:#}); tags show the names every game shares.",
                    g.as_str(),
                    definitions_root.display()
                ));
                None
            }
        })
        .unwrap_or_else(|| {
            if game.is_none() && single_tag_file_backend::folder_holds_halo5_tags(&scan_root, crate::core::bundled::definitions_root()) {
                fallback_names.halo5_first()
            } else {
                fallback_names.clone()
            }
        });
    let entries = Vec::new();
    let tree = build_folder_directory_tree(&scan_root)
        .with_context(|| format!("failed to list folders in {}", scan_root.display()))?;
    // Pre-load a saved index so Groups and search work immediately.
    let all_entries = game
        .and_then(|g| load_entry_index(g.as_str(), &scan_root))
        .unwrap_or_default();
    let reverse_dependencies = game
        .and_then(|g| load_reverse_dependency_index(g.as_str(), &scan_root))
        .filter(|index| !all_entries.is_empty() && all_entries.iter().all(|entry| index.contains_tag(&entry.key)));
    let group_tree = build_group_tree(&all_entries);
    let source = TagSource::LooseFolder {
        root: scan_root,
        game,
        definitions_root: definitions_root.to_path_buf(),
    };
    Ok(LoadedSourceData {
        label,
        tags: store::tag_kit(&source, definitions_root),
        source,
        names,
        game,
        entries: entries.into(),
        tree,
        group_tree,
        // A saved index is a complete scan; an empty one is not saved, so an
        // empty folder still gets its first scan.
        complete_scan: !all_entries.is_empty(),
        all_entries: all_entries.into(),
        reverse_dependencies: reverse_dependencies.map(Arc::new),
        initial_tag: None,
        key_hints: Default::default(),
        chosen_kit_layout: None,
        notices,
    })
}

/// Opens a monolithic cache and creates stable name/group-backed entries.
/// The returned cache is shared through [`TagSource::MonolithicCache`] so later
/// reads do not reopen or duplicate the cache.
pub fn load_monolithic_blob_index(
    blob_index: &Path,
    names: &TagNameIndex,
) -> Result<LoadedSourceData> {
    let root = normalize_blob_index_path(blob_index)?;
    let cache = Arc::new(
        MonolithicCache::open(&root)
            .with_context(|| format!("failed to open monolithic cache {}", root.display()))?,
    );
    let mut entries = Vec::with_capacity(cache.len());
    for entry in cache.iter_tags() {
        if entry.name.is_empty() {
            continue;
        }
        let group_name = crate::core::source::indexed_group_name(names, entry.group_tag);
        let display_path =
            display_str_with_friendly_extension(&entry.name, entry.group_tag, names);
        entries.push(TagEntry {
            key: cache_entry_key(entry.group_tag, &entry.name),
            display_path,
            group_tag: entry.group_tag,
            group_name,
            location: TagEntryLocation::Monolithic {
                name: entry.name.clone(),
                group_tag: entry.group_tag,
            },
        });
    }
    entries.sort_by_cached_key(|a| natural_key(&a.display_path));
    let label = root
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| root.display().to_string());
    let tree = build_tree(&entries);
    let group_tree = build_group_tree(&entries);
    let source = TagSource::MonolithicCache { root, cache };
    Ok(LoadedSourceData {
        label,
        tags: store::tag_kit(&source, crate::core::bundled::definitions_root()),
        source,
        names: names.clone(),
        game: None,
        all_entries: Vec::new().into(),
        entries: entries.into(),
        tree,
        group_tree,
        initial_tag: None,
        key_hints: Default::default(),
        complete_scan: false,
        reverse_dependencies: None,
        chosen_kit_layout: None,
        notices: SourceNotices::default(),
    })
}

/// Mounts every IoStore container in a `Paks` directory as one merged read-only
/// source of Reach tags (Halo: Campaign Evolved). Shared tags live in
/// `pakchunk0`; each level chunk carries that mission's scenario + BSPs, so all
/// packs must be mounted to see the whole tag tree.
pub fn load_iostore_container_set(
    paks_dir: PathBuf,
    fallback_names: &TagNameIndex,
    definitions_root: &Path,
) -> Result<LoadedSourceData> {
    if !paks_dir.is_dir() {
        anyhow::bail!("failed to read {}", paks_dir.display());
    }
    let utocs = mount_order(utocs_under(&paks_dir));
    build_container_set(paks_dir, utocs, fallback_names, definitions_root)
}

/// Mounts a single IoStore container (`.utoc`) — the "open one chunk" path. The
/// resulting source is still a set (of one).
///
/// `pak_root` is the install's `Paks` directory when the caller knows it (it is
/// configured in Settings), and it is what the container is mounted against. A
/// mod ships no directory index, so naming its chunks means reading the base
/// containers it overrides — and those are up in `Paks` when the mod itself is
/// installed in `Paks/~mods`. Rooting at the folder holding the `.utoc` left the
/// mod naming its own chunks off their package headers, under paths that
/// disagree with the base game's; that is the fallback when no root is known.
pub fn load_iostore_container(
    utoc: PathBuf,
    pak_root: Option<PathBuf>,
    fallback_names: &TagNameIndex,
    definitions_root: &Path,
) -> Result<LoadedSourceData> {
    let root = pak_root.unwrap_or_else(|| {
        utoc.parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| utoc.clone())
    });
    build_container_set(root, vec![utoc], fallback_names, definitions_root)
}

/// Mount one more container into an already-loaded container set.
///
/// The alternative — reloading the whole source — rebuilds the workspace from
/// scratch, which costs every open tab, every unsaved document and the Mod
/// Stash. A mod that was just exported into the game's own `Paks` is one file
/// and a handful of tags, so it is folded into the mount that is already there.
///
/// The layering rules are the mount's: an override container ships no directory
/// index, so its paths are recovered against the containers already mounted;
/// it is a mod, so it wins collisions and contributes nothing to the shipped
/// index; and its entries land in sorted position rather than at the end, which
/// is the order the browser draws.
///
/// Returns the number of tags it contributed. A container that carries no tags
/// is kept when it carries cooked packages, as the full mount keeps it, and
/// otherwise is not kept; neither is an error.
pub fn mount_additional_container(
    source: &mut LoadedSourceData,
    utoc: &Path,
    pending_folders: &[String],
) -> Result<usize> {
    let names = source.names.clone();
    let Some(AddedContainer { container, tags }) = source.source.mount_additional_container(utoc, &names)? else {
        return Ok(0);
    };
    // The reader keeps the set as it was mounted when it was made. Remade even
    // for a container without tags: its packages are read through the set too.
    source.tags = store::tag_kit(&source.source, source.tags.definitions_root());
    let TagSource::IoStoreContainerSet { containers, .. } = &source.source else {
        anyhow::bail!("not a Campaign Evolved container source");
    };
    let chunk_label = &containers[container].chunk_label;
    let fresh: Vec<TagEntry> = tags
        .into_iter()
        .map(|tag| {
            let location = TagEntryLocation::Container { container, rel_path: tag.rel_path.clone() };
            container_entry(chunk_label, tag, location, &names)
        })
        .collect();
    let contributed = fresh.len();
    if contributed == 0 {
        // Packages only: no entry, folder or group changes to lay out.
        return Ok(0);
    }
    // Whether the container already mounted at an index sorts after this one
    // in the mount order, and so keeps what both carry: the game, and the
    // next launch's full mount, read the tag from it, so a Save must too.
    let outranks = |existing: usize| source.source.container_outranks(existing, utoc);
    for entry in fresh {
        // Last-wins, exactly as the mount layers packs: a mod taking over a tag
        // replaces the entry rather than adding a second one beside it.
        //
        // The superseded entry's **key is kept**. A key is this application's
        // identity for a tag — open tabs, parsed documents, the undo journal
        // and every cache are filed under it — and a mod's key differs from the
        // pak's only in the container label it happens to be carried by. Minting
        // a new one here left every tab of an exported tag pointing at an entry
        // that no longer existed, showing its raw key and "This tag is no longer
        // in the source", with the user's edits stranded behind it. What changed
        // is where the tag is read from, which is `location`, not what it is.
        //
        // The CE mount leaves `all_entries` empty and works off `entries`; an
        // empty one stays empty rather than becoming a second, partial list.
        // The entry is copied only when both lists keep it.
        if source.all_entries.is_empty() {
            layer_entry(&mut source.entries, entry, outranks);
        } else {
            layer_entry(&mut source.entries, entry.clone(), outranks);
            layer_entry(&mut source.all_entries, entry, outranks);
        }
    }
    crate::core::source::rebuild_folder_tree(source, pending_folders);
    source.group_tree = build_group_tree(source.full_entry_set());
    Ok(contributed)
}

/// Point `existing` at where `entry` reads the same tag from, keeping
/// `existing`'s key (see [`layer_entry`] for why the key stays).
fn supersede_entry(existing: &mut TagEntry, entry: TagEntry) {
    existing.location = entry.location;
    existing.group_name = entry.group_name;
}

/// Lay one newly mounted entry over an existing list, in mount order: it
/// replaces the entry for the same tag unless that one is read from a
/// container `outranks` says sorts after the new one, as a full mount layers
/// them.
///
/// A superseded entry keeps its own `key`. The key is this application's
/// identity for a tag — open tabs, parsed documents, the undo journal and every
/// per-tag cache are filed under it — and it differs between a pak's copy and a
/// mod's only in the container label baked into it. What a new layer changes is
/// where the tag is *read from*, which is `location`, not what it is.
fn layer_entry(entries: &mut Vec<TagEntry>, entry: TagEntry, outranks: impl Fn(usize) -> bool) {
    let superseded = entries.iter().position(|existing| {
        existing.group_tag == entry.group_tag && existing.display_path == entry.display_path
    });
    match superseded {
        Some(position) => {
            let kept = matches!(
                &entries[position].location,
                TagEntryLocation::Container { container, .. } if outranks(*container)
            );
            if !kept {
                supersede_entry(&mut entries[position], entry);
            }
        }
        None => {
            insert_entry_sorted(entries, entry);
        }
    }
}

/// The entry of a container tag, filed under the key of the container that
/// first mounted it (`first_label` is that container's chunk label) and read
/// from `location`.
fn container_entry(first_label: &str, tag: ContainerTag, location: TagEntryLocation, names: &TagNameIndex) -> TagEntry {
    TagEntry {
        key: container_entry_key(first_label, &tag.rel_path),
        display_path: display_str_with_friendly_extension(&tag.logical_path, tag.group_tag, names),
        group_tag: tag.group_tag,
        group_name: tag.group_name,
        location,
    }
}

fn build_container_set(
    root: PathBuf,
    utocs: Vec<PathBuf>,
    fallback_names: &TagNameIndex,
    definitions_root: &Path,
) -> Result<LoadedSourceData> {
    let names = TagNameIndex::load_game(definitions_root, GameId::CampaignEvolved)
        .unwrap_or_else(|_| fallback_names.clone());

    let MountedContainerSet { source, tags } = mount_container_set(root, utocs, &names)?;
    let TagSource::IoStoreContainerSet { root, containers, .. } = &source else {
        unreachable!("a container set mounts as one");
    };
    // A tag a later container overrides (a mod) keeps the key it was first
    // mounted under, as it does when a mod is mounted later (`layer_entry`):
    // otherwise a tab saved after an export carries the base pak's key, and
    // the next launch's full mount files the tag under the mod's.
    let mut entries: Vec<TagEntry> = tags
        .into_iter()
        .map(|mounted| container_entry(&containers[mounted.first_container].chunk_label, mounted.tag, mounted.location, &names))
        .collect();
    entries.sort_by_cached_key(|a| natural_key(&a.display_path));
    let mods = containers.iter().filter(|c| c.is_mod).count();
    let label = format!(
        "{} ({} packs{})",
        root.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Campaign Evolved"),
        containers.len(),
        match mods {
            0 => String::new(),
            1 => ", 1 mod".to_owned(),
            n => format!(", {n} mods"),
        }
    );
    let tree = build_tree(&entries);
    let group_tree = build_group_tree(&entries);
    Ok(LoadedSourceData {
        label,
        tags: store::tag_kit(&source, definitions_root),
        source,
        names,
        game: Some(GameId::CampaignEvolved),
        all_entries: Vec::new().into(),
        entries: entries.into(),
        tree,
        group_tree,
        initial_tag: None,
        key_hints: Default::default(),
        complete_scan: false,
        reverse_dependencies: None,
        chosen_kit_layout: None,
        notices: SourceNotices::default(),
    })
}

/// Reads an entry using the storage and parsing rules of its owning source.
/// Mismatched source/location pairs are rejected rather than guessed.
///
/// The caller's own copy of the saved tag, to edit and write back outside a
/// document. A reader that only looks asks [`read_entry_shared`] instead.
pub fn read_entry(source: &TagSource, entry: &TagEntry) -> Result<TagFile> {
    read_entry_passing(source, entry).map(|read| Arc::unwrap_or_clone(read.tag))
}

/// [`read_entry`] for a reader that only looks: the saved tag as every other
/// reader has it.
pub fn read_entry_shared(source: &TagSource, entry: &TagEntry) -> Result<Arc<TagFile>> {
    read_entry_handle(source, entry).map(|read| read.tag)
}

/// [`read_entry_shared`] with the tag's key and the version it was read at:
/// what an opened document starts from.
pub fn read_entry_handle(source: &TagSource, entry: &TagEntry) -> Result<TagHandle> {
    match table_name(source, entry) {
        Some(name) => store::instances().load(source, &name).map_err(|error| table_error(error, entry)),
        None => read_past_table(source, entry),
    }
}

/// [`read_entry_shared`] for a pass over many tags: it takes what the table
/// holds, and what it reads itself is not kept after it, so a pass never
/// pushes out the tags that pages use.
pub fn read_entry_scan(source: &TagSource, entry: &TagEntry) -> Result<Arc<TagFile>> {
    read_entry_passing(source, entry).map(|read| read.tag)
}

/// The saved tag at `entry` for one reader, leaving no fresh tag in the table.
fn read_entry_passing(source: &TagSource, entry: &TagEntry) -> Result<TagHandle> {
    let Some(name) = table_name(source, entry) else {
        return read_past_table(source, entry);
    };
    TagStore::new(Arc::new(source.clone()), store::instances().clone(), OpenTags::default())
        .passing_view()
        .load(&name)
        .map_err(|error| table_error(error, entry))
}

/// The tag at `entry` if one of `needles` occurs in its file, letter case
/// aside; the file is read once. `None`: none of them does. A tag that is not
/// a loose kit's file is parsed without looking.
///
/// For moves and imports, which go over every tag of a kit to change the few
/// that name one of theirs: the copy is the caller's own.
pub fn read_entry_if_it_names(source: &TagSource, entry: &TagEntry, needles: &[&str]) -> Result<Option<TagFile>> {
    let (TagEntryLocation::LooseFile(path), TagSource::LooseFolder { game, definitions_root, .. }) =
        (&entry.location, source)
    else {
        return read_entry(source, entry).map(Some);
    };
    let failed = || format!("failed to load {}", path.display());
    let bytes = std::fs::read(path).with_context(failed)?;
    if !names_any(&bytes, needles) {
        return Ok(None);
    }
    single_tag_file_backend::parse_loose_tag_vec(bytes, entry.group_tag, entry.group_name.as_deref(), *game, definitions_root)
        .map(Some)
        .with_context(failed)
}

/// Whether one of `needles` occurs in `bytes`, letter case aside. An empty
/// one names nothing.
fn names_any(bytes: &[u8], needles: &[&str]) -> bool {
    /// How much is put in lower case at a time: a second copy of a whole
    /// structure BSP is hundreds of megabytes.
    const WINDOW: usize = 1 << 20;
    let needles: Vec<String> =
        needles.iter().filter(|needle| !needle.is_empty()).map(|needle| needle.to_ascii_lowercase()).collect();
    let Some(longest) = needles.iter().map(String::len).max() else {
        return false;
    };
    let finders: Vec<_> = needles.iter().map(|needle| memchr::memmem::Finder::new(needle.as_bytes())).collect();
    let mut window = Vec::with_capacity(bytes.len().min(WINDOW + longest));
    (0..bytes.len()).step_by(WINDOW).any(|start| {
        // A name that starts in this window ends in it.
        let end = bytes.len().min(start + WINDOW + longest - 1);
        window.clear();
        window.extend(bytes[start..end].iter().map(u8::to_ascii_lowercase));
        finders.iter().any(|finder| finder.find(&window).is_some())
    })
}

/// What the tag table calls the tag at `entry`; `None` when that name would
/// not lead back to it. A loose file must lie in the folder as the source
/// spells it and end in its group's name, which is how the name is turned into
/// a path again (and a classic tag's layout found); a container tag must be
/// the copy its reference resolves to, not one a mod covers.
fn table_name(source: &TagSource, entry: &TagEntry) -> Option<TagFileName> {
    let leads_back = |name: &TagFileName| match (&entry.location, source) {
        (TagEntryLocation::LooseFile(path), TagSource::LooseFolder { root, .. }) => {
            path.strip_prefix(root).is_ok()
                && path.extension().is_some()
                && entry.group_name.as_deref() == Some(name.group_name.as_str())
        }
        (TagEntryLocation::Monolithic { .. }, TagSource::MonolithicCache { .. }) => true,
        (TagEntryLocation::Container { container, rel_path }, TagSource::IoStoreContainerSet { index, .. }) => {
            index.lookup(name.group_tag, &name.name) == Some((*container, rel_path.as_str()))
        }
        // A source of one file is that file, whatever its name leads to; a
        // tag that exists only in memory has nothing to read; any other pair
        // does not belong together.
        _ => false,
    };
    Some(store::tag_file_name(source, entry)).filter(leads_back)
}

/// The tag at `entry` read where it lies, for its reader alone: one the table
/// has no name for ([`table_name`]).
fn read_past_table(source: &TagSource, entry: &TagEntry) -> Result<TagHandle> {
    let (tag, version) = match (&entry.location, source) {
        (TagEntryLocation::LooseFile(path), _) => {
            let (tag, stamp) =
                read_loose_file(source, path, entry).with_context(|| format!("failed to load {}", path.display()))?;
            (tag, TagVersion::File(stamp))
        }
        (TagEntryLocation::Container { container, rel_path }, TagSource::IoStoreContainerSet { containers, .. }) => {
            let mounted = containers.get(*container).context("container index out of range")?;
            let stamp = TagFileStamp::of_file(&mounted.utoc_path).unwrap_or_else(|_| TagFileStamp::unknown());
            let tag = mounted.read_tag(rel_path, &entry.display_path)?;
            (tag, TagVersion::Packed(MountId::of(&mounted.utoc_path, &stamp)))
        }
        (TagEntryLocation::Monolithic { .. }, _) => {
            anyhow::bail!("monolithic entry selected outside a monolithic source")
        }
        (TagEntryLocation::Container { .. }, _) => {
            anyhow::bail!("container entry selected outside a container source")
        }
        (TagEntryLocation::NewContainer { .. }, _) => {
            // A brand-new tag has no backing payload; its bytes live only in the
            // in-memory document. This is only reached if the document was
            // unloaded (e.g. the tab was closed), by which point the new tag is
            // gone.
            anyhow::bail!("unsaved new tag is no longer loaded")
        }
    };
    let key = TagKey::of(source.store_id(), &store::tag_file_name(source, entry));
    Ok(TagHandle { tag: Arc::new(tag), key, version })
}

/// The loose file at `path` parsed as `source` reads its files, and the file
/// as it was read.
fn read_loose_file(source: &TagSource, path: &Path, entry: &TagEntry) -> Result<(TagFile, TagFileStamp)> {
    let TagSource::LooseFolder { game, definitions_root, .. } = source else {
        return read_single_file(path);
    };
    let (bytes, stamp) = read_stamped(path)?;
    let group_name = entry.group_name.as_deref();
    let tag = single_tag_file_backend::parse_loose_tag_vec(bytes, entry.group_tag, group_name, *game, definitions_root)?;
    Ok((tag, stamp))
}

/// A standalone file and the stamp of those exact bytes.
fn read_single_file(path: &Path) -> Result<(TagFile, TagFileStamp)> {
    let (bytes, stamp) = read_stamped(path)?;
    let tag = single_tag_file_backend::parse_non_classic_tag(path, bytes, crate::core::bundled::definitions_root())?;
    Ok((tag, stamp))
}

/// The bytes of the file at `path` and their stamp, its size and time taken
/// first ([`TagFileStamp::of`]).
fn read_stamped(path: &Path) -> std::io::Result<(Vec<u8>, TagFileStamp)> {
    let metadata = std::fs::metadata(path)?;
    let bytes = std::fs::read(path)?;
    let stamp = TagFileStamp::of(&metadata, &bytes);
    Ok((bytes, stamp))
}

/// Why the table gave no tag for `entry`, as an error that still says what
/// kind of file error it was: a pass over a kit skips a file that is gone or
/// locked, and stops at a broken one.
fn table_error(error: TagLoadError, entry: &TagEntry) -> anyhow::Error {
    use std::io::ErrorKind;
    if matches!(error, TagLoadError::NotFound { .. }) {
        return anyhow::Error::new(std::io::Error::new(ErrorKind::NotFound, error));
    }
    // The table keeps the words of a failure; the file says whether it can be
    // opened at all.
    if let (TagLoadError::Unreadable { .. }, TagEntryLocation::LooseFile(path)) = (&error, &entry.location)
        && std::fs::File::open(path).is_err_and(|open| skippable_io_error(&open))
    {
        return anyhow::Error::new(std::io::Error::new(ErrorKind::PermissionDenied, error));
    }
    anyhow::Error::new(error)
}

/// [`single_tag_file_backend::read_tag_at_path`], a Halo 5 tag read with the
/// bundled definitions.
pub fn read_tag_at_path(
    path: &Path,
    game: Option<GameId>,
    definitions_root: Option<&Path>,
    group_tag: u32,
) -> Result<TagFile> {
    single_tag_file_backend::read_tag_at_path(path, game, definitions_root, group_tag, crate::core::bundled::definitions_root())
}

/// [`single_tag_file_backend::read_tag_from_bytes`], a Halo 5 tag read with
/// the bundled definitions.
#[cfg(test)]
pub fn read_tag_from_bytes(
    bytes: &[u8],
    game: Option<GameId>,
    definitions_root: Option<&Path>,
    group_tag: u32,
) -> Result<TagFile> {
    single_tag_file_backend::read_tag_from_bytes(bytes, game, definitions_root, group_tag, crate::core::bundled::definitions_root())
}

/// A revision or import that can give its input buffer to the parsed tag.
pub(crate) fn read_tag_from_vec(
    bytes: Vec<u8>,
    game: Option<GameId>,
    definitions_root: Option<&Path>,
    group_tag: u32,
) -> Result<TagFile> {
    single_tag_file_backend::read_tag_from_vec(bytes, game, definitions_root, group_tag, crate::core::bundled::definitions_root())
}

/// Read a journal snapshot while sharing its input buffer.
pub(crate) fn read_tag_from_shared(
    bytes: Arc<Vec<u8>>,
    game: Option<GameId>,
    definitions_root: Option<&Path>,
    group_tag: u32,
) -> Result<TagFile> {
    single_tag_file_backend::read_tag_from_shared(bytes, game, definitions_root, group_tag, crate::core::bundled::definitions_root())
}

/// [`single_tag_file_backend::probe_tag_group`], a Halo 5 tag's group named
/// by the bundled definitions.
pub fn probe_tag_group(path: &Path) -> Result<Option<u32>> {
    single_tag_file_backend::probe_tag_group(path, crate::core::bundled::definitions_root())
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::TagFieldData;
    use crate::core::bundled::locate_definitions_root;
    use crate::core::document::apply::apply_field_edit;

    /// Containers mount in Unreal's order, the same one Chimp uses, so the two
    /// agree on which mod's copy of a tag wins. Ordered by chunk number and
    /// then case-sensitive path, `B_P` sorted before `a_P` and every plain `_P`
    /// above `a_2_P`.
    #[test]
    fn containers_mount_in_unreals_order() {
        let paks = PathBuf::from("Paks");
        let utocs = [
            "~mods/z_P.utoc",
            "~mods/a_2_P.utoc",
            "pakchunk1-WinGDK.utoc",
            "~mods/B_P.utoc",
            "pakchunk0-WinGDK.utoc",
            "~mods/a_P.utoc",
        ]
        .iter()
        .map(|name| paks.join(name))
        .collect::<Vec<_>>();
        let ordered = mount_order(utocs)
            .iter()
            .map(|path| path.strip_prefix(&paks).unwrap().to_string_lossy().replace('\\', "/"))
            .collect::<Vec<_>>();
        assert_eq!(
            ordered,
            [
                "pakchunk0-WinGDK.utoc",
                "pakchunk1-WinGDK.utoc",
                "~mods/a_P.utoc",
                "~mods/B_P.utoc",
                "~mods/z_P.utoc",
                "~mods/a_2_P.utoc",
            ]
        );
    }

    /// A package is named by the engine's rule: a plugin's `Content/` mounts at
    /// its own name, not `/game`, and maps are packages too.
    #[test]
    fn package_names_follow_the_mount_they_come_from() {
        assert_eq!(
            container_package_name("Meteorite/Content/Tags/sound/x-sound.uasset").as_deref(),
            Some("/game/tags/sound/x-sound"),
        );
        assert_eq!(
            container_package_name("Engine/Content/Maps/Probe.umap").as_deref(),
            Some("/engine/maps/probe"),
        );
        assert_eq!(
            container_package_name("Meteorite/Plugins/Tools/Content/UI/W_Hud.uasset").as_deref(),
            Some("/tools/ui/w_hud"),
        );
        assert_eq!(container_package_name("Meteorite/Content/Tags/x-sound.ubulk"), None);
    }

    static PAKS: std::sync::LazyLock<&'static str> =
        std::sync::LazyLock::new(|| crate::core::test_kits::leak(&crate::core::test_kits::ce_paks()));

    #[test]
    fn container_ref_key_normalizes() {
        let skel = u32::from_be_bytes(*b"skel");
        // Uppercase → lower, trailing NUL stripped, group FOURCC hex-prefixed —
        // matching `build_container_set`'s logical key.
        assert_eq!(
            container_ref_key(skel, "Objects\\Characters\\Elite_AI\\Elite_AI\u{0}"),
            r"736b656c:objects\characters\elite_ai\elite_ai"
        );
        // Idempotent on an already-normalized reference.
        assert_eq!(
            container_ref_key(skel, r"objects\characters\elite_ai\elite_ai"),
            r"736b656c:objects\characters\elite_ai\elite_ai"
        );
    }

    /// Mount the whole `Paks` directory through Baboon's set loader and read a
    /// sample of tags via `read_entry`. Asserts scenarios (only in level chunks)
    /// show up alongside pak0's shared tags. Skipped when the game isn't present.
    #[test]
    fn mount_container_set_and_read_tags() {
        if !Path::new(*PAKS).exists() {
            eprintln!("skipping: {} not present", *PAKS);
            return;
        }
        let defs = Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions");
        let names = TagNameIndex::load_from_definitions(&defs);
        let loaded = load_iostore_container_set(PathBuf::from(*PAKS), &names, &defs)
            .expect("mount container set");

        assert!(
            loaded.entries.len() > 5000,
            "expected thousands of tags, got {}",
            loaded.entries.len()
        );
        assert_eq!(loaded.game.map(GameId::as_str), Some("haloce_evolved"));
        let TagSource::IoStoreContainerSet { ref containers, .. } = loaded.source else {
            panic!("expected a container set");
        };
        assert!(
            containers.len() > 10,
            "expected base + level chunks, got {}",
            containers.len()
        );

        // Scenarios live only in level chunks — proves multi-container merge.
        let scnr = u32::from_be_bytes(*b"scnr");
        let scenarios: Vec<&TagEntry> = loaded
            .entries
            .iter()
            .filter(|e| e.group_tag == scnr)
            .collect();
        eprintln!(
            "mounted {} packs, {} tags, {} scenarios",
            containers.len(),
            loaded.entries.len(),
            scenarios.len()
        );
        for s in scenarios.iter().take(3) {
            eprintln!("  scenario: {}", s.display_path);
        }
        assert!(
            scenarios.len() >= 10,
            "expected ~13 scenarios across level chunks, got {}",
            scenarios.len()
        );
        // Display paths are lowercased and Tags/-stripped.
        for s in &scenarios {
            assert!(
                s.display_path == s.display_path.to_ascii_lowercase(),
                "display path not lowercased: {}",
                s.display_path
            );
            assert!(!s.display_path.to_ascii_lowercase().contains("tags\\"));
        }

        // Read a sample (including every scenario) via the source-aware path.
        let mut sample: Vec<&TagEntry> = scenarios.clone();
        sample.extend(loaded.entries.iter().take(300));
        for entry in sample {
            let tag = read_entry(&loaded.source, entry)
                .unwrap_or_else(|e| panic!("read_entry failed for {}: {e}", entry.display_path));
            assert_eq!(
                tag.group().tag,
                entry.group_tag,
                "group mismatch for {}",
                entry.display_path
            );
        }

        // Reference resolution: a CE `.model` (hlmt) resolves its `animation`
        // (jmad) and `skeleton model` (skel) refs through the container index —
        // the payload the browser tree already mounts, by construction.
        let hlmt = u32::from_be_bytes(*b"hlmt");
        let mut checked = false;
        for entry in loaded.entries.iter().filter(|e| e.group_tag == hlmt) {
            let Ok(model) = read_entry(&loaded.source, entry) else {
                continue;
            };
            let root = model.root();
            let (Some((_, jmad_ref)), Some((_, skel_ref))) = (
                root.read_tag_ref_with_group("animation"),
                root.read_tag_ref_with_group("skeleton model"),
            ) else {
                continue;
            };
            if jmad_ref.trim().is_empty() || skel_ref.trim().is_empty() {
                continue;
            }
            let jmad = loaded
                .source
                .read_container_tag_by_ref(u32::from_be_bytes(*b"jmad"), &jmad_ref)
                .unwrap_or_else(|e| panic!("resolve jmad {jmad_ref}: {e}"));
            assert_eq!(jmad.group().tag, u32::from_be_bytes(*b"jmad"));
            let skel = loaded
                .source
                .read_container_tag_by_ref(u32::from_be_bytes(*b"skel"), &skel_ref)
                .unwrap_or_else(|e| panic!("resolve skel {skel_ref}: {e}"));
            assert_eq!(skel.group().tag, u32::from_be_bytes(*b"skel"));
            eprintln!(
                "resolved refs for {}: {jmad_ref} + {skel_ref}",
                entry.display_path
            );
            checked = true;
            break;
        }
        assert!(
            checked,
            "expected an hlmt carrying both animation and skeleton model refs"
        );
    }

    /// A known game whose group names cannot be read falls back to the
    /// shared names and says so; one whose names load says nothing.
    #[test]
    fn a_kit_whose_group_names_fail_to_load_reports_a_notice() {
        let root = temp_dir("group_names_notice").join("tags");
        std::fs::create_dir_all(&root).unwrap();
        let fallback = TagNameIndex::default();
        let missing = root.join("no-definitions-here");
        let failed = load_editing_kit_layout(root.clone(), "kit".to_owned(), GameId::Halo3, &fallback, &missing)
            .unwrap()
            .notices
            .take();
        let loaded = load_editing_kit_layout(root.clone(), "kit".to_owned(), GameId::Halo3, &fallback, &locate_definitions_root())
            .unwrap()
            .notices
            .take();
        let _ = std::fs::remove_dir_all(root.parent().unwrap());
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert!(failed[0].contains("halo3"), "{failed:?}");
        assert!(loaded.is_empty(), "{loaded:?}");
    }

    fn temp_dir(name: &str) -> PathBuf {
        crate::core::test_kits::unique_temp_path(&format!("paks-{name}"))
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().expect("has a parent")).expect("create dirs");
        std::fs::write(path, b"").expect("write file");
    }

    /// Baboon's own transactional artefacts are not containers. A duplicate
    /// leaves an immutable copy of the `.utoc` beside the container it is about
    /// to mutate, and an export builds its replacement in a hidden folder
    /// inside the destination — mounting either would show the user a mod made
    /// of a half-finished write, and shipping either would put it in a mod.
    #[test]
    fn baboons_own_backups_are_never_mounted() {
        let root = temp_dir("backups");
        touch(&root.join("pakchunk0-WinGDK.utoc"));
        touch(&root.join("pakchunk0-WinGDK.utoc.baboon-duplicate-backup"));
        touch(&root.join("pakchunk0-WinGDK.utoc.baboon-duplicate-backup-3"));
        touch(&root.join("~mods/mymod_P.utoc"));
        touch(&root.join("~mods/mymod_P.utoc.previous"));
        touch(&root.join("~mods/.baboon-export-1234-9/mymod_P.utoc"));

        let mut mounted: Vec<String> = utocs_under(&root)
            .iter()
            .map(|path| {
                path.strip_prefix(&root)
                    .unwrap_or(path)
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        mounted.sort();

        assert_eq!(
            mounted,
            vec![
                "pakchunk0-WinGDK.utoc".to_owned(),
                "~mods/mymod_P.utoc".to_owned()
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    fn container_entry(
        key: &str,
        display_path: &str,
        container: usize,
        rel_path: &str,
    ) -> TagEntry {
        TagEntry {
            key: key.to_owned(),
            display_path: display_path.to_owned(),
            group_tag: 0x62697064,
            group_name: Some("biped".into()),
            location: TagEntryLocation::Container {
                container,
                rel_path: rel_path.to_owned(),
            },
        }
    }

    /// Mounting a mod over a tag must not change what that tag *is*.
    ///
    /// The key is what open tabs, parsed documents and the undo journal are
    /// filed under. Replacing the entry wholesale gave the tag a new identity
    /// derived from the mod's container label, so every tab of a just-exported
    /// tag showed its raw key and "This tag is no longer in the source", with
    /// the user's edits stranded behind it.
    #[test]
    fn a_mod_layered_over_a_tag_leaves_its_identity_alone() {
        let mut entries = vec![container_entry(
            "ublock:pakchunk0-Windows:Meteorite/Content/Tags/objects/brute-biped.ubulk",
            "objects/brute.biped",
            0,
            "Meteorite/Content/Tags/objects/brute-biped.ubulk",
        )];

        layer_entry(
            &mut entries,
            container_entry(
                "ublock:mymod_P:Meteorite/Content/Tags/objects/brute-biped.ubulk",
                "objects/brute.biped",
                4,
                "Meteorite/Content/Tags/objects/brute-biped.ubulk",
            ),
            |_| false,
        );

        assert_eq!(entries.len(), 1, "the mod replaces rather than duplicates");
        assert_eq!(
            entries[0].key,
            "ublock:pakchunk0-Windows:Meteorite/Content/Tags/objects/brute-biped.ubulk",
            "the tag keeps the identity its open tab is filed under"
        );
        // What did change is where it is read from.
        assert!(matches!(
            &entries[0].location,
            TagEntryLocation::Container { container: 4, .. }
        ));
    }

    /// A container mounted later that sorts before one already mounted (an
    /// exported `my_P` under an installed `zz_P`) does not take over the tag
    /// both carry: the game reads it from `zz_P`, and so must a Save.
    #[test]
    fn a_later_mount_that_sorts_first_leaves_the_tag_where_the_game_reads_it() {
        let mut entries = vec![container_entry("ublock:zz_P:x.ubulk", "objects/x.biped", 3, "x.ubulk")];
        layer_entry(
            &mut entries,
            container_entry("ublock:my_P:x.ubulk", "objects/x.biped", 4, "x.ubulk"),
            |existing| existing == 3,
        );
        assert!(matches!(&entries[0].location, TagEntryLocation::Container { container: 3, .. }));

        let mut packages = ContainerPackageIndex::default();
        packages.insert("/game/x".to_owned(), 0, "pak.uasset".to_owned());
        packages.insert("/game/x".to_owned(), 3, "zz.uasset".to_owned());
        packages.insert_below("/game/x".to_owned(), 4, "my.uasset".to_owned(), |existing| existing == 3);
        assert_eq!(packages.lookup("/game/x"), Some((3, "zz.uasset")));
        packages.remove("/game/x", 3);
        assert_eq!(packages.lookup("/game/x"), Some((4, "my.uasset")), "next in mount order");

        let mut index = ContainerTagIndex::default();
        index.insert("k".to_owned(), 3, "zz".to_owned());
        assert_eq!(index.container_for("k"), Some(3));
    }

    /// A container that opens but carries no tag leaves nothing mounted, which
    /// is an error rather than an empty source labelled "(0 packs)".
    #[test]
    fn a_mount_that_keeps_no_container_is_an_error() {
        let dir = crate::core::test_kits::unique_temp_dir("ce-tagless-container");
        let utoc = dir.join("audioonly_P.utoc");
        let mut writer = blam_tags::iostore::container::writer::OverrideContainerWriter::new();
        writer.add_chunk(
            blam_tags::iostore::container::writer::make_chunk_id(7, 0, blam_tags::iostore::container::writer::CHUNK_TYPE_BULK_DATA),
            vec![3; 64],
        );
        writer.write(&utoc).expect("write a tagless container");
        let definitions = locate_definitions_root();
        let names = TagNameIndex::load_from_definitions(&definitions);
        let mounted = load_iostore_container(utoc, None, &names, &definitions);
        let _ = std::fs::remove_dir_all(&dir);
        let error = match mounted {
            Ok(source) => panic!("a tagless container mounted as {:?}", source.label),
            Err(error) => error.to_string(),
        };
        assert!(error.contains("no Halo tags"), "{error}");
    }

    #[test]
    fn a_tag_only_the_mod_carries_is_added_in_sorted_position() {
        let mut entries = vec![
            container_entry("ublock:pak:a.ubulk", "objects/a.biped", 0, "a.ubulk"),
            container_entry("ublock:pak:z.ubulk", "objects/z.biped", 0, "z.ubulk"),
        ];

        layer_entry(
            &mut entries,
            container_entry("ublock:mymod_P:m.ubulk", "objects/m.biped", 4, "m.ubulk"),
            |_| false,
        );

        let order: Vec<&str> = entries
            .iter()
            .map(|entry| entry.display_path.as_str())
            .collect();
        assert_eq!(
            order,
            ["objects/a.biped", "objects/m.biped", "objects/z.biped"],
            "a new tag lands beside its neighbours, not at the bottom of the list"
        );
    }

    /// The game root of an install that has had a mod exported into it: a
    /// stray `.utoc` sits beside the executable. The real containers must win.
    #[test]
    fn the_install_layout_beats_a_stray_container_in_the_root() {
        let root = temp_dir("stray");
        let paks = root.join("Meteorite").join("Content").join("Paks");
        touch(&root.join("mymod-WinGDK_P.utoc"));
        touch(&paks.join("pakchunk0-WinGDK.utoc"));

        assert_eq!(find_paks_dir(&root), Some(paks));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Picking the `Paks` directory itself still resolves to itself.
    #[test]
    fn picking_the_paks_directory_resolves_to_itself() {
        let root = temp_dir("direct");
        let paks = root.join("Meteorite").join("Content").join("Paks");
        touch(&paks.join("pakchunk0-WinGDK.utoc"));

        assert_eq!(find_paks_dir(&paks), Some(paks.clone()));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A bare directory of containers not named `Paks` is still accepted, as
    /// the last resort rather than the first check.
    #[test]
    fn a_bare_container_directory_is_still_accepted() {
        let root = temp_dir("bare");
        touch(&root.join("pakchunk0-WinGDK.utoc"));

        assert_eq!(find_paks_dir(&root), Some(root.clone()));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The real install, which is what surfaced this: its root holds an
    /// exported `mymod-WinGDK_P.utoc`. Skipped when the game is not present.
    #[test]
    fn the_real_install_root_resolves_to_its_paks_directory() {
        static ROOT: std::sync::LazyLock<&'static str> =
            std::sync::LazyLock::new(|| crate::core::test_kits::leak(&crate::core::test_kits::ce_install()));
        if !Path::new(*ROOT).is_dir() {
            eprintln!("skipping: set BLAM_TEST_CE to the Campaign Evolved install");
            return;
        }
        assert_eq!(
            find_paks_dir(Path::new(*ROOT)),
            Some(
                PathBuf::from(*ROOT)
                    .join("Meteorite")
                    .join("Content")
                    .join("Paks")
            )
        );
    }

    #[test]
    fn a_folder_with_no_containers_is_not_an_install() {
        let root = temp_dir("none");
        touch(&root.join("readme.txt"));

        assert_eq!(find_paks_dir(&root), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// End-to-end check of what Export Mod actually writes, short of the game
    /// loading it: take a real container tag, change a byte, write an override
    /// container, then read the tag back out of that container.
    ///
    /// The mounted install and one of its container tags, longer than a
    /// header, with its last byte flipped: an edit that keeps the tag's length,
    /// so an export takes the common same-size path.
    struct PickedTag {
        defs: PathBuf,
        names: TagNameIndex,
        loaded: LoadedSourceData,
        container: usize,
        rel_path: String,
        original: Vec<u8>,
        edited: Vec<u8>,
    }

    /// Mount the install at [`PAKS`] and pick a tag to edit, or say why the
    /// test is skipped: no install, or `writes` and no permission to write a
    /// mod into it.
    fn mount_and_pick_editable_tag(writes: bool) -> Option<PickedTag> {
        if !Path::new(*PAKS).exists() {
            eprintln!("skipping: {} not present", *PAKS);
            return None;
        }
        if writes && !crate::core::test_kits::ce_install_writable() {
            eprintln!("skipping: writes a mod into the install; set BLAM_TEST_CE_WRITABLE to allow it");
            return None;
        }
        let defs = Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions");
        let names = TagNameIndex::load_from_definitions(&defs);
        let loaded =
            load_iostore_container_set(PathBuf::from(*PAKS), &names, &defs).expect("mount");
        let TagSource::IoStoreContainerSet { ref containers, .. } = loaded.source else {
            panic!("expected a container set");
        };
        let (container, rel_path, original) = loaded
            .entries
            .iter()
            .find_map(|entry| match &entry.location {
                TagEntryLocation::Container {
                    container,
                    rel_path,
                } => {
                    let archive = &containers.get(*container)?.archive;
                    let bytes = archive.read(rel_path).ok()?;
                    (bytes.len() > 64).then(|| (*container, rel_path.clone(), bytes))
                }
                _ => None,
            })
            .expect("a readable container tag");
        let mut edited = original.clone();
        let last = edited.len() - 1;
        edited[last] ^= 0xFF;
        Some(PickedTag { defs, names, loaded, container, rel_path, original, edited })
    }

    /// Reported as "it creates the pak but ingame nothing happens", and the
    /// in-game load has never been verified on this machine — so this pins down
    /// whether the artifact carries the edit at all.
    #[test]
    fn exported_mod_container_carries_the_edited_bytes() {
        let Some(PickedTag { defs: _, names: _, loaded, container, rel_path, original, edited }) = mount_and_pick_editable_tag(false) else {
            return;
        };
        let TagSource::IoStoreContainerSet { ref containers, .. } = loaded.source else {
            unreachable!("mount_and_pick_editable_tag mounts a container set");
        };

        let archive = containers[container].archive.clone();
        let dir = crate::core::test_kits::unique_temp_dir("modexport");
        std::fs::create_dir_all(&dir).expect("temp dir");
        let out = dir.join("mymod-WinGDK_P.utoc");
        blam_tags::iostore::container::writer::write_mod_container_ex(
            &[(archive.as_ref(), rel_path.as_str(), edited.as_slice())],
            &[],
            &out,
        )
        .expect("write override container");

        // The game discovers containers by scanning `Paks/*.pak`, so all three
        // files have to be there — a missing stub is a mod that never loads.
        for ext in ["utoc", "ucas", "pak"] {
            let path = out.with_extension(ext);
            assert!(path.is_file(), "{} was not written", path.display());
            eprintln!(
                "{}: {} bytes",
                path.file_name().unwrap().to_string_lossy(),
                std::fs::metadata(&path).unwrap().len()
            );
        }

        // An override container carries chunks by id with no directory index --
        // the game resolves packages through the global store, not this TOC --
        // so the payload is checked by chunk rather than by path. The chunk id
        // itself is taken from the base archive when the override is built, so
        // it matches the tag it is overriding by construction.
        let reopened =
            blam_tags::iostore::IoStoreArchive::open(&out).expect("reopen exported container");
        // Two chunks even for a same-size edit: the tag and its paired
        // `.uasset`. The `.uasset` rides along so the mod stays editable — in-place
        // surgery can only repoint chunks the container already has, and without
        // it a later size-changing edit could never rewrite the declared length.
        assert_eq!(
            reopened.chunk_count(),
            2,
            "an override should carry the tag and its .uasset"
        );
        let ub_id = archive
            .chunk_id_for(&rel_path)
            .expect("the base names the tag's chunk");
        let ub_chunk = reopened
            .find_chunk(&ub_id)
            .expect("the override reuses the base chunk id");
        let served = reopened
            .read_chunk(ub_chunk)
            .expect("read the override chunk");
        assert_eq!(
            served, edited,
            "the exported container did not carry the edited bytes for {rel_path}"
        );
        assert_ne!(
            served, original,
            "the exported container carried the base bytes"
        );
        eprintln!("override verified for {rel_path} ({} bytes)", served.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An exported mod opens EMPTY in the browser: an override container is
    /// addressed by chunk id and ships with no directory index, so the file list
    /// it advertises is nothing at all. Assert on what the tag browser actually
    /// derives — the mounted entries — not on the raw chunks, which were already
    /// fine while the UI showed an empty tree.
    #[test]
    fn a_mod_container_lists_its_tags_when_opened_on_its_own() {
        let Some(PickedTag { defs, names, loaded, container, rel_path, original: _, edited }) = mount_and_pick_editable_tag(true) else {
            return;
        };
        let TagSource::IoStoreContainerSet { ref containers, .. } = loaded.source else {
            unreachable!("mount_and_pick_editable_tag mounts a container set");
        };

        // Write the mod into the game's own Paks folder, which is where mods
        // live and therefore where they get opened from.
        let out =
            PathBuf::from(*PAKS).join(format!("baboon-listing-test-{}_P.utoc", std::process::id()));
        let archive = containers[container].archive.clone();
        blam_tags::iostore::container::writer::write_mod_container_ex(
            &[(archive.as_ref(), rel_path.as_str(), edited.as_slice())],
            &[],
            &out,
        )
        .expect("write override container");

        // No install root known: the container has only the folder it is in.
        // Caught, so the mod is removed from the install even if mounting it
        // panics.
        let opened = std::panic::catch_unwind(|| load_iostore_container(out.clone(), None, &names, &defs));
        // The mounted source holds the container's files open, and Windows
        // won't delete an open file: take what the checks need and drop it
        // before removing the mod.
        let outcome = opened.map(|result| {
            result.map(|opened| {
                let listed = opened.entries.iter().any(|entry| match &entry.location {
                    TagEntryLocation::Container { rel_path: p, .. } => *p == rel_path,
                    _ => false,
                });
                (opened.entries.len(), listed)
            })
        });
        for ext in ["utoc", "ucas", "pak"] {
            let _ = std::fs::remove_file(out.with_extension(ext));
        }
        let (count, listed) = outcome
            .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
            .expect("mount the exported mod on its own");

        assert!(count > 0, "opening a mod container listed no tags at all");
        assert!(listed, "the overridden tag {rel_path} was not listed");
        eprintln!("mod container listed {count} tag(s); found {rel_path}");
    }

    /// Mods are commonly installed in a folder under `Paks` — `~mods`, `~.mods`
    /// — not loose beside the game's own paks. The game finds them there because
    /// UE scans the pak folder recursively; a flat scan mounted the base game
    /// and reported no sign of the mod at all.
    ///
    /// Both ways in are covered: mounting the install, and opening the mod's own
    /// `.utoc` against the install root the app already knows.
    #[test]
    fn a_mod_installed_below_the_paks_folder_is_mounted() {
        let Some(PickedTag { defs, names, loaded, container, rel_path, original: _, edited }) = mount_and_pick_editable_tag(true) else {
            return;
        };
        let TagSource::IoStoreContainerSet { ref containers, .. } = loaded.source else {
            unreachable!("mount_and_pick_editable_tag mounts a container set");
        };

        let mods_dir = PathBuf::from(*PAKS).join("~mods");
        std::fs::create_dir_all(&mods_dir).expect("create the mod folder");
        let out = mods_dir.join(format!("baboon-submod-test-{}_P.utoc", std::process::id()));
        blam_tags::iostore::container::writer::write_mod_container_ex(
            &[(
                containers[container].archive.as_ref(),
                rel_path.as_str(),
                edited.as_slice(),
            )],
            &[],
            &out,
        )
        .expect("write override container");

        // Everything from here has to clean up after itself: the mod is sitting
        // in the user's install and must not outlive the test.
        let result = std::panic::catch_unwind(|| {
            // Mounting the install must serve the tag out of the mod, not the
            // base pak it overrides.
            let with_mod = load_iostore_container_set(PathBuf::from(*PAKS), &names, &defs)
                .expect("remount the install");
            let TagSource::IoStoreContainerSet {
                containers: ref mounted,
                ..
            } = with_mod.source
            else {
                panic!("expected a container set");
            };
            let served = with_mod
                .entries
                .iter()
                .find_map(|entry| match &entry.location {
                    TagEntryLocation::Container {
                        container,
                        rel_path: p,
                    } if *p == rel_path => {
                        let mounted = mounted.get(*container)?;
                        Some((mounted.utoc_path.clone(), mounted.archive.read(p).ok()?))
                    }
                    _ => None,
                })
                .expect("the overridden tag is in the mounted set");
            assert_eq!(
                served.0,
                out,
                "{rel_path} is still served by {}, not the mod under ~mods",
                served.0.display()
            );
            assert_eq!(served.1, edited, "the mod's bytes were not the ones served");

            // Opening the mod alone, against the install root the app knows.
            let opened =
                load_iostore_container(out.clone(), Some(PathBuf::from(*PAKS)), &names, &defs)
                    .expect("mount the mod against the install");
            let listed = opened.entries.iter().any(|entry| match &entry.location {
                TagEntryLocation::Container { rel_path: p, .. } => *p == rel_path,
                _ => false,
            });
            assert!(
                listed,
                "the mod listed {} tag(s), none of them {rel_path}",
                opened.entries.len()
            );
        });

        for ext in ["utoc", "ucas", "pak"] {
            let _ = std::fs::remove_file(out.with_extension(ext));
        }
        let _ = std::fs::remove_dir(&mods_dir);
        if let Err(payload) = result {
            std::panic::resume_unwind(payload);
        }
        eprintln!("a mod under ~mods served {rel_path}");
    }

    /// Save a tag that is being served by an already-exported mod: edit, export,
    /// reload the folder, edit again, Save. The mod outranks the base pak, so
    /// the save writes into the MOD — which ships no directory index, and
    /// resolving the write through a freshly opened handle failed with
    /// `path not found in container`.
    #[test]
    fn a_tag_served_by_an_exported_mod_can_be_saved_into_it_again() {
        let Some(PickedTag { defs, names, loaded, container, rel_path, original: _, edited: exported }) = mount_and_pick_editable_tag(true) else {
            return;
        };
        let TagSource::IoStoreContainerSet { ref containers, .. } = loaded.source else {
            unreachable!("mount_and_pick_editable_tag mounts a container set");
        };

        // Export the mod into the game's own Paks folder, where mods live.
        let out =
            PathBuf::from(*PAKS).join(format!("baboon-resave-test-{}_P.utoc", std::process::id()));
        blam_tags::iostore::container::writer::write_mod_container_ex(
            &[(
                containers[container].archive.as_ref(),
                rel_path.as_str(),
                exported.as_slice(),
            )],
            &[],
            &out,
        )
        .expect("write override container");

        // Everything from here has to clean up after itself: the mod is sitting
        // in the user's install and must not outlive the test.
        let result = std::panic::catch_unwind(|| {
            let opened = load_iostore_container(out.clone(), None, &names, &defs)
                .expect("mount the exported mod");
            let TagSource::IoStoreContainerSet {
                ref root,
                ref containers,
                ..
            } = opened.source
            else {
                panic!("expected a container set");
            };
            let (index, rel) = opened
                .entries
                .iter()
                .find_map(|entry| match &entry.location {
                    TagEntryLocation::Container {
                        container,
                        rel_path: p,
                    } if *p == rel_path => Some((*container, p.clone())),
                    _ => None,
                })
                .expect("the mod serves the overridden tag");

            let mut resaved = exported.clone();
            resaved[0..4].copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
            let mounted = &containers[index];
            blam_tags::iostore::container::writer::overwrite_tag_in_place_with(
                &mounted.archive,
                &mounted.utoc_path,
                &rel,
                &resaved,
            )
            .expect("save into the mod container");

            // What the app does next: reopen the pak it just wrote. A plain
            // reopen loses the recovered file list, and the tag becomes
            // unreadable and unsaveable for the rest of the session.
            let reopened = reopen_container_archive(root, containers, index)
                .expect("reopen the written container");
            assert_eq!(
                reopened.read(&rel).expect("read the tag back"),
                resaved,
                "the mod did not serve the re-saved bytes"
            );
        });

        for ext in ["utoc", "ucas", "pak"] {
            let _ = std::fs::remove_file(out.with_extension(ext));
        }
        if let Err(payload) = result {
            std::panic::resume_unwind(payload);
        }
        eprintln!("re-saved {rel_path} into its own exported mod");
    }

    /// A fresh classic tag of `definition`, as the bytes it saves to.
    fn classic_bytes(definition: &str, engine: blam_tags::tag_files::tag_files_dx9::ClassicEngine) -> Vec<u8> {
        let tag =
            TagFile::new_classic(crate::core::test_kits::definitions().join(definition), engine).unwrap();
        let bytes = tag.write_to_bytes().unwrap();
        assert!(blam_tags::tag_files::tag_files_dx9::ClassicHeader::parse(&bytes).is_some(), "{definition} is not classic");
        bytes
    }

    /// Groups whose classic layout is not named what the cross-game table
    /// calls them: Halo CE's `mode` is `model.json` (not `render_model`) and
    /// its `coll` is `model_collision_geometry.json`; Halo 2's `gldf` is
    /// `chocolate_mountain.json`. Each failed with "failed to load classic
    /// layout" when re-read from bytes or from disk.
    #[test]
    fn classic_tags_read_back_with_their_own_games_layout() {
        let defs = crate::core::test_kits::definitions();
        let dir = crate::core::test_kits::unique_temp_dir("classic-layout");
        use blam_tags::tag_files::tag_files_dx9::ClassicEngine;
        for (game, engine, definition, group) in [
            (GameId::HaloCe, ClassicEngine::HaloCe, "haloce_mcc/model.json", *b"mode"),
            (
                GameId::HaloCe,
                ClassicEngine::HaloCe,
                "haloce_mcc/model_collision_geometry.json",
                *b"coll",
            ),
            (GameId::Halo2, ClassicEngine::Halo2V4, "halo2_mcc/chocolate_mountain.json", *b"gldf"),
        ] {
            let group = u32::from_be_bytes(group);
            let bytes = classic_bytes(definition, engine);
            read_tag_from_bytes(&bytes, Some(game), Some(defs), group)
                .unwrap_or_else(|error| panic!("{definition} from bytes: {error:#}"));
            let path = dir.join("tag");
            std::fs::write(&path, &bytes).unwrap();
            read_tag_at_path(&path, Some(game), Some(defs), group)
                .unwrap_or_else(|error| panic!("{definition} from disk: {error:#}"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// TAG-LOAD W2: a loose classic tag no longer `stat`s its layout file
    /// before reading, yet still reads, and a missing layout or definitions
    /// folder still says so, as the check before the read did (the control:
    /// the same bytes read with the layout present).
    #[test]
    fn a_classic_tag_without_its_layout_still_says_what_is_missing() {
        let defs = crate::core::test_kits::definitions();
        let bytes = classic_bytes("haloce_mcc/model.json", blam_tags::tag_files::tag_files_dx9::ClassicEngine::HaloCe);
        let entry = TagEntry {
            key: "a".into(),
            display_path: "a.model".into(),
            group_tag: u32::from_be_bytes(*b"mode"),
            group_name: Some(crate::core::source::intern_group_name("model")),
            location: TagEntryLocation::LooseFile(PathBuf::from("a.model")),
        };
        single_tag_file_backend::parse_loose_tag(&bytes, entry.group_tag, entry.group_name.as_deref(), Some(GameId::HaloCe), defs).expect("reads with its layout");
        let empty = crate::core::test_kits::unique_temp_dir("classic-no-layout");
        std::fs::create_dir_all(empty.join("haloce_mcc")).unwrap();
        let error = format!("{:#}", single_tag_file_backend::parse_loose_tag(&bytes, entry.group_tag, entry.group_name.as_deref(), Some(GameId::HaloCe), &empty).unwrap_err());
        assert!(error.starts_with("no group definition for mode at "), "{error}");
        let gone = empty.join("not_there");
        let error = format!("{:#}", single_tag_file_backend::parse_loose_tag(&bytes, entry.group_tag, entry.group_name.as_deref(), Some(GameId::HaloCe), &gone).unwrap_err());
        assert_eq!(error, crate::core::bundled::definitions_missing_message(&gone));
        let _ = std::fs::remove_dir_all(&empty);
    }

    /// A name is found in any letter case and across the seam of two windows,
    /// and no name at all is found nowhere.
    #[test]
    fn a_name_is_found_wherever_it_lies_in_the_file() {
        let seam = 1 << 20;
        let mut bytes = vec![0u8; seam + 64];
        bytes[seam - 5..seam + 8].copy_from_slice(b"Objects\\Crate");
        assert!(names_any(&bytes, &["weapons\\rifle", "objects\\CRATE"]));
        assert!(!names_any(&bytes, &["objects\\crates"]));
        assert!(!names_any(&bytes, &[""]));
        assert!(!names_any(&bytes, &[]));
        assert!(!names_any(&[], &["objects\\crate"]));
    }

    /// Whoever goes over many tags passes over one whose file is gone, which
    /// it sees by the error, whether the table was asked or the file itself.
    #[test]
    fn a_tag_whose_file_is_gone_says_so() {
        use blam_tags::tag_file_backends::tag_files_scan::skippable_file_error;
        let root = crate::core::test_kits::guarded_temp_dir("loading-gone");
        let source = TagSource::LooseFolder {
            root: root.path().to_path_buf(),
            game: Some(GameId::Halo3),
            definitions_root: locate_definitions_root(),
        };
        // The second is named otherwise than its group, so the table cannot
        // name it.
        for file in ["crate.model", "crate.old_model"] {
            let entry = TagEntry {
                key: file.to_owned(),
                display_path: file.to_owned(),
                group_tag: u32::from_be_bytes(*b"hlmt"),
                group_name: Some(crate::core::source::intern_group_name("model")),
                location: TagEntryLocation::LooseFile(root.path().join(file)),
            };
            for read in [read_entry(&source, &entry).err(), read_entry_shared(&source, &entry).err()] {
                let error = read.expect("no such file");
                assert!(skippable_file_error(&error), "{error:#}");
                assert!(format!("{error:#}").contains("failed to load "), "{error:#}");
            }
        }
    }

    /// Undo and redo snapshot a document as `write_to_bytes` and restore it
    /// through `read_tag_from_shared`. A classic (Halo CE / Halo 2) document
    /// snapshots in classic format, which only the classic reader with the
    /// game's layout can parse; the MCC reader refuses it.
    #[test]
    fn a_classic_snapshot_restores_through_the_classic_reader() {
        // A Halo 2 `sound_mix` as a classic file: the 64-byte header (group
        // and `BLM!` stored reversed), the root block header, one zeroed
        // element. Read through the same reader a loose classic tag uses.
        let group = u32::from_be_bytes(*b"snmx");
        let definitions = locate_definitions_root();
        let layout =
            blam_tags::TagLayout::from_json(definitions.join("halo2_mcc/sound_mix.json")).unwrap();
        let root = layout.block_layouts[layout.header.tag_group_block_index as usize].struct_index;
        let size = layout.struct_layouts[root as usize].size;
        let mut bytes = vec![0u8; 64];
        bytes[36..40].copy_from_slice(b"xmns");
        bytes[60..64].copy_from_slice(b"!MLB");
        bytes.extend_from_slice(b"dfbt");
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&(size as u32).to_le_bytes());
        bytes.resize(bytes.len() + size, 0);
        let mut tag = crate::core::source::read_tag_from_bytes(
            &bytes,
            Some(GameId::Halo2),
            Some(&definitions),
            group,
        )
        .expect("a classic tag");
        apply_field_edit(&mut tag, "left stereo gain", "-3").unwrap();
        let snapshot = Arc::new(tag.write_to_bytes().expect("snapshot"));

        assert!(
            TagFile::read_from_bytes(&snapshot).is_err(),
            "the MCC reader cannot parse a classic snapshot"
        );
        assert!(
            read_tag_from_shared(Arc::clone(&snapshot), None, None, group).is_err(),
            "a classic snapshot needs the game to find its layout"
        );
        let restored = read_tag_from_shared(
            Arc::clone(&snapshot),
            Some(GameId::Halo2),
            Some(&locate_definitions_root()),
            group,
        )
        .expect("restore");
        assert!(matches!(
            restored.container,
            blam_tags::tag_files::single_tag_file::TagContainer::Classic { .. }
        ));
        let gain = |tag: &TagFile| match tag.root().field_path("left stereo gain")?.value()? {
            TagFieldData::Real(value) => Some(value),
            _ => None,
        };
        assert_eq!(gain(&restored), Some(-3.0), "the edit survives the round trip");
        assert_eq!(restored.write_to_bytes().unwrap().as_slice(), snapshot.as_slice());
    }

    /// A session written before the chosen folder was recorded holds the
    /// resolved `Paks` directory. Restoring from it put that directory back
    /// into the recents list on every launch, which is how "Paks" kept
    /// reappearing however often it was removed.
    #[test]
    fn a_paks_directory_walks_back_up_to_the_opened_folder() {
        let root = crate::core::test_kits::unique_temp_path("paks");
        let paks = root.join("Meteorite").join("Content").join("Paks");
        std::fs::create_dir_all(&paks).unwrap();
        // `find_paks_dir` needs a container present to recognise the folder.
        std::fs::write(paks.join("pakchunk0-WinGDK.utoc"), []).unwrap();

        assert_eq!(super::install_root_for_paks(&paks), root);
        // Already the opened folder: nothing to strip.
        assert_eq!(super::install_root_for_paks(&root), root);
        // The shorter layout the resolver also accepts.
        assert_eq!(
            super::install_root_for_paks(&root.join("Content").join("Paks")),
            root
        );
        // An unfamiliar layout is left exactly as it is rather than guessed at.
        let odd = root.join("somewhere").join("Paks");
        assert_eq!(super::install_root_for_paks(&odd), odd);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Tests against a Campaign Evolved install's containers; each skips
    /// without one.
    mod ce_paks {
        // Separating the game's own packs from mods installed into the same tree.
        //
        // Baboon mounts the pak folder recursively, exactly as the game does, so a mod
        // in `Paks/~mods` -- or loose in `Paks` -- is mounted and wins every collision.
        // That is correct for reading, and it silently redefined "as the game ships it"
        // to mean "as this install currently loads it": every comparison against a
        // modded tag came back empty, including a mod compared against an earlier export
        // of itself.

        use super::*;
        use crate::core::test_kits::{TempDirGuard, ce_paks_present, mount_ce_paks, mounted_ce_mod};

        /// The game's own packs must not be mistaken for mods, or every tag would be
        /// compared against nothing and the whole shipped layer would be empty.
        #[test]
        fn the_games_own_packs_are_not_mods() {
            let Some(loaded) = mount_ce_paks() else { return };
            let TagSource::IoStoreContainerSet {
                containers,
                shipped,
                ..
            } = &loaded.source
            else {
                panic!("not a container set");
            };
            let pakchunks = containers
                .iter()
                .filter(|container| container.chunk_label.starts_with("pakchunk"))
                .collect::<Vec<_>>();
            assert!(!pakchunks.is_empty(), "the install has pakchunk containers");
            for container in pakchunks {
                assert!(
                    !container.is_mod,
                    "{} is one of the game's own packs",
                    container.chunk_label
                );
            }
            assert!(
                !shipped.is_empty(),
                "the shipped layer holds the game's own payloads"
            );
        }

        /// Every tag the browser serves from a mod must still resolve to the game's own
        /// copy, or "what does this change about the game?" answers itself with
        /// "nothing" -- which is exactly what a user reported after installing an
        /// earlier export of their own mod.
        #[test]
        fn a_modded_tag_still_resolves_to_the_shipped_copy() {
            let Some(loaded) = mount_ce_paks() else { return };
            let TagSource::IoStoreContainerSet {
                containers,
                shipped,
                ..
            } = &loaded.source
            else {
                panic!("not a container set");
            };
            let mods = containers
                .iter()
                .enumerate()
                .filter(|(_, container)| container.is_mod)
                .map(|(index, container)| (index, container.chunk_label.clone()))
                .collect::<Vec<_>>();
            if mods.is_empty() {
                eprintln!("skipping: no mod is installed in this Paks folder");
                return;
            }
            eprintln!(
                "{} mod container(s): {}",
                mods.len(),
                mods.iter()
                    .map(|(_, label)| label.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            let mod_indices = mods.iter().map(|(index, _)| *index).collect::<Vec<_>>();
            let mut checked = 0usize;
            for entry in &loaded.entries {
                let TagEntryLocation::Container {
                    container,
                    rel_path,
                } = &entry.location
                else {
                    continue;
                };
                if !mod_indices.contains(container) {
                    continue;
                }
                checked += 1;
                // The mod is what the mount resolved the tag to -- that part is correct,
                // it is what the game loads.
                let mounted = crate::core::source::read_entry(&loaded.source, entry)
                    .unwrap_or_else(|error| panic!("read {} as mounted: {error}", entry.display_path));
                // ...and the game's own copy has to remain reachable beside it.
                let base = crate::core::source::read_shipped_entry(&loaded.source, entry)
                    .unwrap_or_else(|error| panic!("read {} as shipped: {error}", entry.display_path));
                let Some(base) = base else {
                    eprintln!(
                        "{} exists only in the mod, nothing shipped to compare",
                        entry.display_path
                    );
                    continue;
                };
                let shipped_container = shipped
                    .container_for(rel_path)
                    .expect("a shipped copy was just read");
                assert!(
                    !mod_indices.contains(&shipped_container),
                    "{} resolved its shipped copy to a mod",
                    entry.display_path
                );
                // Whether the mod actually changed anything is up to the mod; what
                // matters is that both sides are now readable and distinct.
                let (base_bytes, mounted_bytes) = (
                    base.write_to_bytes().expect("serialize shipped"),
                    mounted.write_to_bytes().expect("serialize mounted"),
                );
                eprintln!(
                    "{}: shipped {} bytes from container {shipped_container}, mounted {} bytes from \
                 container {container} ({})",
                    entry.display_path,
                    base_bytes.len(),
                    mounted_bytes.len(),
                    if base_bytes == mounted_bytes {
                        "identical"
                    } else {
                        "differs"
                    }
                );
            }
            assert!(checked > 0, "at least one tag is served from a mod");
        }

        /// A mod exported under a name nothing was mounted under is folded into the
        /// mount that is already there, rather than needing a reload — which rebuilds
        /// the workspace and costs every open tab and the Mod Stash with it.
        #[test]
        fn a_freshly_written_mod_can_be_mounted_without_reloading() {
            let Some(paks) = ce_paks_present() else { return };
            let Some(mut loaded) = mount_ce_paks() else { return };
            let before = loaded.entries.len();
            let containers_before = match &loaded.source {
                TagSource::IoStoreContainerSet { containers, .. } => containers.len(),
                _ => panic!("not a container set"),
            };
            let Some(donor) = mounted_ce_mod(&loaded)
            else {
                eprintln!("skipping: no mod container in this Paks folder to copy");
                return;
            };
            // Inside the real Paks tree, because an index-less container's chunks are
            // named from the containers it overrides and those are found from the root.
            let scratch = paks.join(format!(".baboon-mount-test-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&scratch);
            std::fs::create_dir_all(&scratch).expect("scratch dir");
            // Removed however the test ends: the game walks `Paks` recursively,
            // so a `_P` container left behind by a failed assertion would load
            // as a live mod.
            let _cleanup = TempDirGuard::adopt(scratch.clone());
            let target = scratch.join("freshly_written_P.utoc");
            for extension in ["utoc", "ucas", "pak"] {
                let from = donor.with_extension(extension);
                if from.exists() {
                    std::fs::copy(&from, target.with_extension(extension)).expect("copy container");
                }
            }

            // What every open tab, parsed document and undo stack is filed under.
            let keys_before: Vec<String> = loaded
                .entries
                .iter()
                .map(|entry| entry.key.clone())
                .collect();

            let contributed = crate::core::source::mount_additional_container(&mut loaded, &target, &[])
                .expect("mount the freshly written mod");

            // Mounting a mod over a tag changes where it is read from, never what it
            // is. Anything else orphans the tabs of the tags that were just exported.
            for key in &keys_before {
                assert!(
                    loaded.entries.iter().any(|entry| entry.key == *key),
                    "{key} lost its identity when the mod was mounted over it"
                );
            }

            let TagSource::IoStoreContainerSet { containers, .. } = &loaded.source else {
                panic!("not a container set");
            };
            assert_eq!(
                containers.len(),
                containers_before + 1,
                "the new container joined the set"
            );
            let mounted = containers.last().expect("the new container");
            assert!(
                mounted.is_mod,
                "a container outside the game's own packs is a mod"
            );
            assert_eq!(mounted.utoc_path, target);
            // A copy of an already-mounted mod may add nothing the original does
            // not already serve; the checks below are about its tags, so say when
            // there were none to check rather than pass quietly.
            if contributed == 0 {
                eprintln!(
                    "skipping the entry checks: the copied mod contributed no tag the original \
                     does not already serve"
                );
            }
            if contributed > 0 {
                // Its tags are reachable through the mount, in sorted position, and
                // readable — which is the whole point of not needing the reload.
                assert!(loaded.entries.len() >= before);
                let entry = loaded
                    .entries
                    .iter()
                    .find(|entry| matches!(
                        &entry.location,
                        TagEntryLocation::Container { container, .. } if *container == containers.len() - 1
                    ))
                    .cloned()
                    .expect("the new container's tags are in the entry list");
                crate::core::source::read_entry(&loaded.source, &entry).expect("read through the new mount");
                assert!(
                    loaded
                        .entries
                        .windows(2)
                        .all(|pair| crate::core::source::natural_key(&pair[0].display_path)
                            <= crate::core::source::natural_key(&pair[1].display_path)),
                    "entries stay in the order the browser draws"
                );
            }
            // Mounting the same file twice is a no-op rather than a second container.
            assert_eq!(
                crate::core::source::mount_additional_container(&mut loaded, &target, &[]).expect("idempotent"),
                0
            );

        }

        /// The export target has to be recognised as a mounted container before the
        /// writer runs, since that is what decides whether a mapping must be released.
        #[test]
        fn an_export_over_a_mounted_container_is_detected() {
            let Some(loaded) = mount_ce_paks() else { return };
            let TagSource::IoStoreContainerSet { containers, .. } = &loaded.source else {
                panic!("not a container set");
            };
            let target = containers
                .first()
                .expect("the install mounts containers")
                .utoc_path
                .clone();
            assert_eq!(
                crate::core::source::mounted_containers_at(&loaded.source, &target),
                vec![0],
                "exporting over a mounted container is detected"
            );
            let free = target.with_file_name("a-name-nothing-has-taken_P.utoc");
            assert!(
                crate::core::source::mounted_containers_at(&loaded.source, &free).is_empty(),
                "an unused name is free to write"
            );
        }
    }
}

#[cfg(test)]
mod halo5_tests {
    use super::*;
    #[test]
    #[ignore = "requires an extracted Halo 5 tag dump; set BLAM_TEST_H5_DUMP"]
    fn extracted_xbox_tag_uses_standard_source_document_and_snapshot_reads() {
        let root = std::env::var_os("BLAM_TEST_H5_DUMP").expect("set BLAM_TEST_H5_DUMP");
        let path =
            PathBuf::from(root).join("tag_dump/objects/characters/grunt_mecha/grunt_mecha.biped");
        let original = std::fs::read(&path).unwrap();
        let definitions = crate::core::bundled::locate_definitions_root();
        let names = TagNameIndex::load_from_definitions(&definitions);
        let loaded = load_single_file(path.clone(), &names).unwrap();
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].group_tag, u32::from_be_bytes(*b"bipd"));
        let (_, tag) = loaded.initial_tag.unwrap();
        assert!(tag.is_halo5());
        assert_eq!(tag.write_to_bytes().unwrap(), original);
        let restored =
            read_tag_from_bytes(&original, None, Some(&definitions), tag.group().tag).unwrap();
        assert!(restored.is_halo5());
        assert_eq!(restored.write_to_bytes().unwrap(), original);
        let folder = TagSource::LooseFolder {
            root: path.parent().unwrap().to_path_buf(),
            game: None,
            definitions_root: definitions,
        };
        let discovered = super::super::loose_file_entry(path.parent().unwrap(), &path, &names)
            .unwrap()
            .unwrap();
        assert_eq!(discovered.group_tag, tag.group().tag);
        let reread = read_entry(&folder, &loaded.entries[0]).unwrap();
        assert_eq!(reread.write_to_bytes().unwrap(), original);
    }
}
