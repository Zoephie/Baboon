//! Tag source loading and source-aware tag reads.

use crate::core::format::TagNameIndexExt as _;
use super::*;
use blam_tags::tag_files::tag_files_sync::TagFileStamp;

/// Loads one self-describing non-classic tag and seeds the document cache with it.
/// Classic tags intentionally require folder loading so their game layout is known.
pub fn load_single_file(path: PathBuf, names: &TagNameIndex) -> Result<LoadedSourceData> {
    let tag = read_non_classic_tag(&path)
        .with_context(|| format!("failed to load {}", path.display()))?;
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
    let entries = vec![entry];
    Ok(LoadedSourceData {
        label: display_path,
        source: TagSource::SingleFile { path },
        names: names.clone(),
        game: None,
        tree: build_tree(&entries),
        group_tree: build_group_tree(&entries),
        all_entries: Vec::new().into(),
        reverse_dependencies: None,
        entries: entries.into(),
        initial_tag: Some((key, tag)),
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
            if game.is_none() && super::tree::folder_holds_halo5_tags(&scan_root) {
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
    let reverse_dependencies =
        game.and_then(|g| load_reverse_dependency_index(g.as_str(), &scan_root));
    let group_tree = build_group_tree(&all_entries);
    Ok(LoadedSourceData {
        label,
        source: TagSource::LooseFolder {
            root: scan_root,
            game,
            definitions_root: definitions_root.to_path_buf(),
        },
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
    Ok(LoadedSourceData {
        label,
        source: TagSource::MonolithicCache { root, cache },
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

/// Every mountable `.utoc` at or beneath `dir`.
///
/// Recursive because UE's own discovery is: `FPakPlatformFile::FindPakFilesInDirectory`
/// walks the pak folder with `IterateDirectoryRecursively`, which is what makes
/// the `~mods` convention work in game. A flat scan mounted the base game and
/// silently ignored every mod installed one directory down — the mod's tags were
/// simply absent from the browser.
fn utocs_under(dir: &Path) -> Vec<PathBuf> {
    WalkDir::new(dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(walkdir::DirEntry::into_path)
        .filter(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("utoc"))
        })
        // `global.utoc` has no directory index; it would fail to open anyway.
        .filter(|p| {
            !p.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("global.utoc"))
        })
        .filter(|p| !is_container_backup(p))
        .collect()
}

/// Containers in the order they mount, lowest priority first, so a later one
/// wins on any collision (Unreal's last-wins). This is the engine's rule, the
/// one the Chimp workspace mounts by: patch containers (`*_P`) rank by their
/// chunk version — a plain `_P` below `_2_P` — then `pakchunk` number, then
/// path without regard to case. Sorting by chunk number and path alone put
/// every mod after the game but ordered mods by case-sensitive name, so with
/// two mods overriding one tag the browser and Chimp edited different copies.
fn mount_order(mut utocs: Vec<PathBuf>) -> Vec<PathBuf> {
    utocs.sort_by(|a, b| blam_tags::iostore::world::compare_mount_paths(a, b));
    utocs
}

/// Whether a path is one of Baboon's own transactional artefacts rather than a
/// container anyone should mount or ship.
///
/// A duplicate writes an immutable `<name>.utoc.baboon-duplicate-backup[-N]`
/// beside the container before it mutates it, and an export builds its
/// replacement in a `.baboon-export-…` folder. Neither ends in `.utoc`, so
/// nothing mounts them today — but that is a consequence of how they happen to
/// be named, and it is exactly the kind of thing a later rename would undo
/// silently. Stated here, and asserted in the tests.
pub fn is_container_backup(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if name.contains(".baboon-duplicate-backup") || name.ends_with(".previous") {
        return true;
    }
    path.components().any(|component| {
        component
            .as_os_str()
            .to_string_lossy()
            .starts_with(".baboon-export-")
    })
}

/// Other `.utoc`s in the pak tree at `root` that aren't already mounted, opened
/// purely so an index-less container's chunk ids can be resolved back to paths.
/// Only ones that carry a directory index are any use as a reference.
fn sibling_reference_archives(root: &Path, mounted: &[PathBuf]) -> Vec<IoStoreArchive> {
    utocs_under(root)
        .into_iter()
        .filter(|p| !mounted.contains(p))
        .filter_map(|p| IoStoreArchive::open(&p).ok())
        .filter(|archive| !archive.entries().is_empty())
        .collect()
}

/// Reopen one mounted container from disk after it was written to.
///
/// Not just `IoStoreArchive::open`: an override/mod container ships no
/// directory index, so a plain reopen comes back knowing none of its paths and
/// every later read or save of a tag in it fails. Rebuild the file list exactly
/// as the mount did — from the other mounted containers plus the siblings in
/// `root` — so the recovered paths agree with the `rel_path`s already recorded
/// in the tag entries.
pub fn reopen_container_archive(
    root: &Path,
    containers: &[MountedContainer],
    index: usize,
) -> Result<IoStoreArchive> {
    let target = containers
        .get(index)
        .ok_or_else(|| anyhow::anyhow!("container provenance is stale"))?;
    let mut archive = IoStoreArchive::open(&target.utoc_path)?;
    if archive.entries().is_empty() {
        let mounted: Vec<PathBuf> = containers.iter().map(|c| c.utoc_path.clone()).collect();
        let references = sibling_reference_archives(root, &mounted);
        let bases: Vec<&IoStoreArchive> = containers
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != index)
            .map(|(_, c)| c.archive.as_ref())
            .chain(references.iter())
            .collect();
        archive.recover_entries(&bases, None);
    }
    Ok(archive)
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
    let (root, mounted_paths, container_index) = {
        let TagSource::IoStoreContainerSet {
            root, containers, ..
        } = &source.source
        else {
            anyhow::bail!("not a Campaign Evolved container source");
        };
        if containers
            .iter()
            .any(|mounted| paths_are_same_file(&mounted.utoc_path, utoc))
        {
            return Ok(0);
        }
        (
            root.clone(),
            containers
                .iter()
                .map(|mounted| mounted.utoc_path.clone())
                .collect::<Vec<_>>(),
            containers.len(),
        )
    };
    // Whether the container already mounted at an index sorts after this one
    // in the mount order, and so keeps what both carry: the game, and the
    // next launch's full mount, read the tag from it, so a Save must too.
    let mount_paths = mounted_paths.clone();
    let outranks = |existing: usize| {
        mount_paths
            .get(existing)
            .is_some_and(|path| blam_tags::iostore::world::compare_mount_paths(path, utoc) == std::cmp::Ordering::Greater)
    };
    let mut archive = IoStoreArchive::open(utoc)?;
    // Decided before recovery fills in the missing names, exactly as the mount
    // does: shipping no directory index at all is the strongest signal there
    // is, and `recover_entries` erases it.
    let is_mod = archive.entries().is_empty() || !is_shipped_container_path(&root, utoc);
    if archive.entries().is_empty() {
        let TagSource::IoStoreContainerSet { containers, .. } = &source.source else {
            anyhow::bail!("not a Campaign Evolved container source");
        };
        let mut mounted = mounted_paths;
        mounted.push(utoc.to_path_buf());
        let references = sibling_reference_archives(&root, &mounted);
        let bases: Vec<&IoStoreArchive> = containers
            .iter()
            .map(|c| c.archive.as_ref())
            .chain(references.iter())
            .collect();
        archive.recover_entries(&bases, None);
    }
    let chunk_label = container_chunk_label(utoc);
    let ArchiveContents { packages: pending_packages, tags } =
        index_archive(&archive, &chunk_label, container_index, &names);
    let mut fresh: Vec<TagEntry> = Vec::with_capacity(tags.len());
    let mut pending_index: Vec<(String, String)> = Vec::with_capacity(tags.len());
    for tag in tags {
        pending_index.push((tag.layer_key, tag.rel_path));
        fresh.push(tag.entry);
    }
    // A container with cooked packages but no tags (audio or other assets, or
    // a mod overriding only those) is still kept, exactly as the full mount
    // keeps it: sounds and other imports resolve through its packages, and
    // `containers[idx]` is how they are read.
    if fresh.is_empty() && pending_packages.is_empty() {
        return Ok(0);
    }
    {
        let TagSource::IoStoreContainerSet {
            containers,
            index,
            packages,
            ..
        } = &mut source.source
        else {
            anyhow::bail!("not a Campaign Evolved container source");
        };
        for (key, rel_path) in pending_index {
            let index = Arc::make_mut(index);
            if !index.container_for(&key).is_some_and(outranks) {
                index.insert(key, container_index, rel_path);
            }
        }
        for (package, rel_path) in pending_packages {
            Arc::make_mut(packages).insert_below(package, container_index, rel_path, outranks);
        }
        // Not added to the shipped index: a mod's copy of a tag is never what
        // the game ships, and that distinction is what "what does this mod
        // change?" is answered from.
        containers.push(MountedContainer {
            utoc_path: utoc.to_path_buf(),
            chunk_label,
            is_mod,
            archive: Arc::new(archive),
        });
    }
    let contributed = fresh.len();
    if contributed == 0 {
        // Packages only: no entry, folder or group changes to lay out.
        return Ok(0);
    }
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

/// One container's tags and cooked packages, named as the mount names them.
struct ArchiveContents {
    /// Each cooked package's name and its path in the container.
    packages: Vec<(String, String)>,
    tags: Vec<ArchiveTag>,
}

/// One tag a container carries.
struct ArchiveTag {
    /// `{group:08x}:{logical path}`: the key containers layer the tag by.
    layer_key: String,
    /// The payload's path in the container, in its original case.
    rel_path: String,
    entry: TagEntry,
}

/// What `archive`, mounted as container `container_index`, carries. The full
/// mount and mounting one more container both read a container through
/// here, so the two always list a container's tags alike.
fn index_archive(
    archive: &IoStoreArchive,
    chunk_label: &str,
    container_index: usize,
    names: &TagNameIndex,
) -> ArchiveContents {
    let packages = archive
        .entries()
        .iter()
        .filter_map(|e| container_package_name(&e.path).map(|package| (package, e.path.clone())))
        .collect();
    let mut tags = Vec::new();
    for e in archive.ublock_entries() {
        let Some((tag_name, group_longname)) = parse_ublock_stem(&e.path) else {
            continue;
        };
        // A known group long-name yields the FOURCC and also filters out
        // non-tag `.ubulk` bulk data whose fake "group" isn't a real group.
        let Some(group_tag) = names.group_tag_for(group_longname) else {
            continue;
        };
        // Strip the `Tags/` root (that folder IS the Halo tags root, so the
        // remainder is tag-reference-relative), then lowercase folders/name
        // for consistency with lowercase tag references. `rel_path` keeps
        // ORIGINAL case for the case-sensitive container read.
        let logical = container_tag_path(&e.path, tag_name);
        let display_path = display_str_with_friendly_extension(&logical, group_tag, names);
        tags.push(ArchiveTag {
            layer_key: format!("{group_tag:08x}:{logical}"),
            rel_path: e.path.clone(),
            entry: TagEntry {
                key: container_entry_key(chunk_label, &e.path),
                display_path,
                group_tag,
                group_name: crate::core::source::indexed_group_name(names, group_tag),
                location: TagEntryLocation::Container {
                    container: container_index,
                    rel_path: e.path.clone(),
                },
            },
        });
    }
    ArchiveContents { packages, tags }
}

fn build_container_set(
    root: PathBuf,
    utocs: Vec<PathBuf>,
    fallback_names: &TagNameIndex,
    definitions_root: &Path,
) -> Result<LoadedSourceData> {
    let names = TagNameIndex::load_game(definitions_root, GameId::CampaignEvolved)
        .unwrap_or_else(|_| fallback_names.clone());

    let mut containers: Vec<MountedContainer> = Vec::new();
    let mut entries: Vec<TagEntry> = Vec::new();
    // Dedup/layer by lowercase logical key; later packs (higher chunk) win.
    let mut seen: HashMap<String, usize> = HashMap::new();
    // Same key → the payload the mount resolved it to, for reference lookups.
    let mut index = ContainerTagIndex::default();
    // Cooked package names over the same containers, for following UE imports.
    let mut packages = ContainerPackageIndex::default();
    // The same payloads as the game's own packs have them, mods excluded.
    let mut shipped = ShippedTagIndex::default();
    let mut opened_any = false;

    // Open every container up front. A mod/override container addresses its
    // chunks by id and so ships with no directory index at all; naming its
    // contents needs the containers it overrides as reference, which may not
    // have been opened yet at its turn in the list.
    let mut opened: Vec<(PathBuf, Option<IoStoreArchive>)> = Vec::new();
    for utoc in utocs {
        // Skip containers we can't parse (e.g. index-less globals).
        if let Ok(archive) = IoStoreArchive::open(&utoc) {
            opened.push((utoc, Some(archive)));
        }
    }
    let needs_recovery = |slot: &Option<IoStoreArchive>| matches!(slot, Some(archive) if archive.entries().is_empty());
    // Which of these are mods, decided before recovery fills in the missing
    // names: shipping no directory index at all is the strongest signal there
    // is, and it is gone the moment `recover_entries` runs.
    let is_mod: Vec<bool> = opened
        .iter()
        .map(|(utoc, archive)| needs_recovery(archive) || !is_shipped_container_path(&root, utoc))
        .collect();
    // Naming an index-less container's chunks means resolving their ids against
    // the containers it overrides. On the "open one chunk" path — a mod sitting
    // in the game's own Paks folder — those aren't in the set, so pull the
    // siblings in as references. They name chunks and contribute no tags.
    let references: Vec<IoStoreArchive> = if opened.iter().any(|(_, a)| needs_recovery(a)) {
        let mounted: Vec<PathBuf> = opened.iter().map(|(p, _)| p.clone()).collect();
        sibling_reference_archives(&root, &mounted)
    } else {
        Vec::new()
    };
    for i in 0..opened.len() {
        if !needs_recovery(&opened[i].1) {
            continue;
        }
        // Lift the target out so the rest can be borrowed as its references.
        let Some(mut archive) = opened[i].1.take() else {
            continue;
        };
        let bases: Vec<&IoStoreArchive> = opened
            .iter()
            .filter_map(|(_, a)| a.as_ref())
            .chain(references.iter())
            .collect();
        archive.recover_entries(&bases, None);
        opened[i].1 = Some(archive);
    }

    for (position, (utoc, archive)) in opened.into_iter().enumerate() {
        let Some(archive) = archive else { continue };
        let is_mod = is_mod.get(position).copied().unwrap_or(false);
        opened_any = true;
        let chunk_label = container_chunk_label(&utoc);
        let container_index = containers.len();
        let archive = Arc::new(archive);
        // Packages are only committed once we know the container is kept —
        // `container_index` is provisional until then, because packs that
        // contribute neither tags nor packages are dropped and the next pack
        // reuses the slot.
        let ArchiveContents { packages: pending_packages, tags } =
            index_archive(&archive, &chunk_label, container_index, &names);
        let contributed = !tags.is_empty();

        for ArchiveTag { layer_key: dedup_key, rel_path, entry } in tags {
            // Later packs win, matching the `entries[existing] = entry` override.
            index.insert(dedup_key.clone(), container_index, rel_path.clone());
            // The shipped layer records only the game's own packs, so a mod
            // taking over a tag leaves the base copy reachable.
            if !is_mod {
                shipped.insert(&rel_path, container_index);
            }
            match seen.get(&dedup_key) {
                // A later container overriding a tag is what a mod does. The
                // tag keeps the key it was first mounted under, as it does when
                // a mod is mounted later (`layer_entry`): otherwise a tab saved
                // after an export carries the base pak's key, and the next
                // launch's full mount files the tag under the mod's.
                Some(&existing) => {
                    supersede_entry(&mut entries[existing], entry);
                }
                None => {
                    seen.insert(dedup_key, entries.len());
                    entries.push(entry);
                }
            }
        }

        // Keep packs that contributed tags or cooked packages (drops empty
        // stubs). A package-only container (audio or other assets, or a mod
        // overriding only those) is how tags reach their `AkAudioEvent`s and
        // other imports: dropped with its packages, those resolved to nothing.
        if contributed || !pending_packages.is_empty() {
            for (pkg, rel) in pending_packages {
                packages.insert(pkg, container_index, rel);
            }
            containers.push(MountedContainer {
                utoc_path: utoc,
                chunk_label,
                is_mod,
                archive,
            });
        }
    }

    if !opened_any {
        anyhow::bail!("no readable IoStore containers found in {}", root.display());
    }
    // Containers that carry no tag (audio-only or Blueprint-only mods, or a
    // non-Halo container) can leave nothing to browse.
    if entries.is_empty() {
        anyhow::bail!("no Halo tags found in {}", root.display());
    }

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
        source: TagSource::IoStoreContainerSet {
            root,
            containers,
            index: Arc::new(index),
            packages: Arc::new(packages),
            shipped: Arc::new(shipped),
        },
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

/// Locate the container directory for a Campaign Evolved install, given the
/// folder the user picked.
///
/// The canonical install layouts are tried first, and only then whether the
/// picked folder is itself full of containers. That order matters: an exported
/// mod leaves a `.utoc` in the game root, and checking the root first would
/// mount that one stray file and report an install with no tags in it. A
/// directory named `Paks` holding containers is a far stronger signal than a
/// loose `.utoc` beside the executable.
///
/// Picking the `Paks` directory itself still works — the recursive pass
/// includes the starting directory.
pub fn find_paks_dir(root: &Path) -> Option<PathBuf> {
    for candidate in [
        root.join("Meteorite").join("Content").join("Paks"),
        root.join("Content").join("Paks"),
    ] {
        if dir_has_utoc(&candidate) {
            return Some(candidate);
        }
    }
    for entry in WalkDir::new(root)
        .max_depth(4)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if entry.file_type().is_dir()
            && entry.file_name().eq_ignore_ascii_case("Paks")
            && dir_has_utoc(entry.path())
        {
            return Some(entry.path().to_path_buf());
        }
    }
    // Last resort: a directory of containers that is not named `Paks`.
    dir_has_utoc(root).then(|| root.to_path_buf())
}

/// Walk up from a resolved `Paks` directory to the folder a user would have
/// picked to open it.
///
/// Sessions written before the chosen folder was recorded hold the inner path,
/// and restoring from it remembers *that* as a recent folder -- so "Paks"
/// reappeared after every restart however often it was removed. Walking up
/// while the parent still resolves to the same directory undoes that without
/// assuming a particular layout.
pub fn install_root_for_paks(paks_dir: &Path) -> PathBuf {
    // The two layouts `find_paks_dir` looks for directly, in its own order.
    // Probing it instead would walk too far: it also *searches* four levels
    // down, so distant ancestors resolve to this same directory and the walk
    // would climb out of the install entirely.
    for suffix in [
        ["Meteorite", "Content", "Paks"].as_slice(),
        ["Content", "Paks"].as_slice(),
    ] {
        let mut candidate = paks_dir;
        let matched = suffix.iter().rev().all(|expected| {
            let hit = candidate
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case(expected));
            if hit && let Some(parent) = candidate.parent() {
                candidate = parent;
            }
            hit
        });
        if matched {
            return candidate.to_path_buf();
        }
    }
    paks_dir.to_path_buf()
}

fn dir_has_utoc(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .any(|e| {
            e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("utoc"))
        })
}

/// The tag path of a container's `.ubulk` payload, lowercased like the tag
/// references that name it: `Meteorite/Content/Tags/Objects/Crate-scenery.ubulk`
/// holds the tag `objects\crate`. The payload path is Unreal's, separated by
/// `/`; the tag path is the game's.
fn container_tag_path(payload: &str, tag_name: &str) -> String {
    let after = strip_tags_root(payload);
    let folder = after.rsplit_once('/').map_or("", |(folder, _)| folder);
    tag_path::join(&tag_path::from_unreal(folder), tag_name).to_ascii_lowercase()
}

/// Strip the leading `Tags/` root (optionally under `Meteorite/Content/`),
/// case-insensitively. The remainder is relative to the Halo tags root.
fn strip_tags_root(path: &str) -> &str {
    // A mod's own directory index can hold any name, and a multi-byte
    // character straddling the prefix length must not panic: the helper
    // answers `None` for it.
    ["Meteorite/Content/Tags/", "Tags/", "Meteorite/Content/"]
        .into_iter()
        .find_map(|prefix| crate::core::tag_path::strip_prefix_ignore_ascii_case(path, prefix))
        .unwrap_or(path)
}

/// Whether `utoc` looks like one of the game's own containers rather than a mod
/// installed into the same tree.
///
/// Two independent signals, both of which a mod fails: the game's packs are named
/// `pakchunk<N>[-platform]`, and they sit directly in `Paks`. Mods are named
/// whatever their author chose — and the convention the game itself relies on is
/// to drop them in a subfolder like `~mods`, which is why they are found at all.
/// A third and stronger signal (shipping no directory index) is checked at the
/// mount, where it is still observable.
fn is_shipped_container_path(paks_root: &Path, utoc: &Path) -> bool {
    chunk_number(utoc) != u32::MAX
        && utoc
            .parent()
            .is_some_and(|parent| paths_are_same_dir(parent, paks_root))
}

/// Directory comparison that survives the two forms the same folder arrives in:
/// the walked path under a mounted root, and the root the caller configured.
fn paths_are_same_dir(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

/// Whether two paths name the same file, including when it does not exist yet —
/// which is the case that matters for an export about to create one.
pub fn paths_are_same_file(left: &Path, right: &Path) -> bool {
    // Names first, because they decide it without touching the disk: this runs
    // once per mounted container on every frame the export review is open, and
    // an install can mount ninety of them.
    match (left.file_name(), right.file_name()) {
        (Some(left_name), Some(right_name)) if left_name.eq_ignore_ascii_case(right_name) => {}
        _ => return false,
    }
    if left == right {
        return true;
    }
    if let (Ok(left), Ok(right)) = (left.canonicalize(), right.canonicalize()) {
        return left == right;
    }
    // The target does not exist yet, so compare the directories instead. Names
    // are compared case-insensitively throughout: Windows, the only platform
    // where writing over a mapped container fails at all, folds case, and
    // erring towards "same file" refuses an export rather than breaking one.
    match (left.parent(), right.parent()) {
        (Some(left_dir), Some(right_dir)) => paths_are_same_dir(left_dir, right_dir),
        _ => false,
    }
}

/// The shipped payload bytes for `entry`, without parsing them.
///
/// Parsing a 7 MB scenario to answer "is this byte-identical to what ships?" is
/// most of the cost of the question. Used by the export review, which asks it
/// for every stashed tag.
pub fn read_shipped_entry_bytes(source: &TagSource, entry: &TagEntry) -> Result<Option<Vec<u8>>> {
    let (
        TagEntryLocation::Container { rel_path, .. },
        TagSource::IoStoreContainerSet {
            containers,
            shipped,
            ..
        },
    ) = (&entry.location, source)
    else {
        return Ok(None);
    };
    let Some(index) = shipped.container_for(rel_path) else {
        return Ok(None);
    };
    containers
        .get(index)
        .context("shipped container index out of range")?
        .read_bytes(rel_path)
        .map(Some)
}

impl MountedContainer {
    /// The payload at `rel_path` in this pack, its error naming the pack.
    pub fn read_bytes(&self, rel_path: &str) -> Result<Vec<u8>> {
        self.archive
            .read(rel_path)
            .map_err(|e| anyhow!("failed to read {rel_path} from {}: {e}", self.chunk_label))
    }

    /// The tag at `rel_path` in this pack: [`Self::read_bytes`], parsed, a
    /// parse error naming the tag as `label`.
    pub fn read_tag(&self, rel_path: &str, label: &str) -> Result<TagFile> {
        parse_container_tag(&self.read_bytes(rel_path)?, label)
    }
}

/// Parse a container tag's payload, a byte-complete self-describing tag (no
/// external layout needed), its error naming the tag as `label`.
pub(crate) fn parse_container_tag(bytes: &[u8], label: &str) -> Result<TagFile> {
    TagFile::read_from_bytes(bytes).map_err(|e| anyhow!("failed to parse {label}: {e}"))
}

/// Read a container tag as the **game's own packs** have it, ignoring any mod
/// mounted over it.
///
/// `Ok(None)` for a tag no shipped pack carries: a mod added it, so there is
/// nothing to compare against rather than nothing changed. Every "what does this
/// change about the game?" answer has to come from here, because [`read_entry`]
/// deliberately reads what the *game* would load, mods included.
pub fn read_shipped_entry(source: &TagSource, entry: &TagEntry) -> Result<Option<TagFile>> {
    let Some(bytes) = read_shipped_entry_bytes(source, entry)? else {
        return Ok(None);
    };
    parse_container_tag(&bytes, &entry.display_path).map(Some)
}

/// The mounted containers an export to `out_utoc` would overwrite.
///
/// Mounting maps a container's `.ucas` into memory, and the export replaces that
/// file wholesale; on Windows, truncating a mapped file fails outright
/// (`ERROR_USER_MAPPED_FILE`, os error 1224). Since mods installed under `Paks`
/// are mounted, re-exporting a mod over itself is exactly that collision.
pub fn mounted_containers_at(source: &TagSource, out_utoc: &Path) -> Vec<usize> {
    let TagSource::IoStoreContainerSet { containers, .. } = source else {
        return Vec::new();
    };
    containers
        .iter()
        .enumerate()
        .filter(|(_, container)| paths_are_same_file(&container.utoc_path, out_utoc))
        .map(|(index, _)| index)
        .collect()
}

/// Parse the chunk id from a `pakchunk<N>-...utoc` filename (u32::MAX if none),
/// so `pakchunk0` sorts first as the base.
fn chunk_number(utoc: &Path) -> u32 {
    // The engine's mount order reads the stem in lowercase; so does this,
    // so `PakChunk7` ranks where the game mounts it.
    utoc.file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
        .and_then(|s| s.strip_prefix("pakchunk"))
        .and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|s| s.parse().ok())
        .unwrap_or(u32::MAX)
}

/// [`read_entry`], plus what a loose kit's file looked like when it was read,
/// so an open document can tell later whether its file has changed. Other
/// sources give no stamp.
pub fn read_entry_stamped(source: &TagSource, entry: &TagEntry) -> Result<(TagFile, Option<TagFileStamp>)> {
    let (TagEntryLocation::LooseFile(path), TagSource::LooseFolder { game, definitions_root, .. }) =
        (&entry.location, source)
    else {
        return Ok((read_entry(source, entry)?, None));
    };
    (|| {
        let metadata = std::fs::metadata(path)?;
        let bytes = std::fs::read(path)?;
        let stamp = TagFileStamp::of(&metadata, &bytes);
        anyhow::Ok((parse_loose_tag(&bytes, entry, *game, definitions_root)?, Some(stamp)))
    })()
    .with_context(|| format!("failed to load {}", path.display()))
}

/// Reads an entry using the storage and parsing rules of its owning source.
/// Mismatched source/location pairs are rejected rather than guessed.
///
/// The caller's own tag, to change as it likes: a loose tag open in the
/// editor is the document copied. A reader that only looks asks
/// [`read_entry_shared`] instead.
pub fn read_entry(source: &TagSource, entry: &TagEntry) -> Result<TagFile> {
    read_entry_as(source, entry, super::store::Use::Own).map(Arc::unwrap_or_clone)
}

/// [`read_entry`] for a reader that only looks: a loose tag open in the
/// editor comes back as the document's own version, shared rather than
/// copied (a whole copy of a large tag was hundreds of milliseconds). Drop
/// it once read, so the document's next edit does not pay for a copy.
pub fn read_entry_shared(source: &TagSource, entry: &TagEntry) -> Result<Arc<TagFile>> {
    read_entry_as(source, entry, super::store::Use::Share)
}

/// [`read_entry_shared`], a loose tag taken from the tag store as `how`
/// says ([`super::store`]).
fn read_entry_as(source: &TagSource, entry: &TagEntry, how: super::store::Use) -> Result<Arc<TagFile>> {
    match (&entry.location, source) {
        (
            TagEntryLocation::LooseFile(path),
            TagSource::LooseFolder {
                game,
                definitions_root,
                ..
            },
        ) => read_loose_tag(path, entry, *game, definitions_root, how)
            .with_context(|| format!("failed to load {}", path.display())),
        (TagEntryLocation::LooseFile(path), _) => read_non_classic_tag(path)
            .map(Arc::new)
            .with_context(|| format!("failed to load {}", path.display())),
        (
            TagEntryLocation::Monolithic { name, group_tag },
            TagSource::MonolithicCache { cache, .. },
        ) => cache.read_tag_by_name(*group_tag, name).map(Arc::new).with_context(|| {
            format!(
                "failed to load {} from monolithic cache",
                entry.display_path
            )
        }),
        (TagEntryLocation::Monolithic { .. }, _) => {
            anyhow::bail!("monolithic entry selected outside a monolithic source")
        }
        (
            TagEntryLocation::Container {
                container,
                rel_path,
            },
            TagSource::IoStoreContainerSet { containers, .. },
        ) => {
            containers
                .get(*container)
                .context("container index out of range")?
                .read_tag(rel_path, &entry.display_path)
                .map(Arc::new)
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
    }
}

/// The layout file for a classic tag of `group_tag`, named by the game's own
/// `_meta.json`. The cross-game group table names the newest game's group: for
/// Halo CE's `mode` it says `render_model`, a file Halo CE does not have (its
/// layout is `model.json`).
fn classic_layout_path(definitions_root: &Path, game: GameId, group_tag: u32) -> Result<PathBuf> {
    let names = TagNameIndex::load_game(definitions_root, game)?;
    let group_name = names.name_for(group_tag).with_context(|| {
        format!(
            "{} has no group {}",
            game.as_str(),
            blam_tags::format_group_tag(group_tag)
        )
    })?;
    Ok(definitions_root
        .join(game.as_str())
        .join(format!("{group_name}.json")))
}

/// Read a tag at `path` for preview/decoding (e.g. a referenced bitmap), handling
/// classic Halo CE / Halo 2 tags that need a JSON layout + `read_classic_tag_file`
/// rather than the plain `TagFile::read`. `group_tag` selects the classic layout.
pub fn read_tag_at_path(
    path: &Path,
    game: Option<GameId>,
    definitions_root: Option<&Path>,
    group_tag: u32,
) -> Result<TagFile> {
    read_tag_from_bytes(&std::fs::read(path)?, game, definitions_root, group_tag)
}

/// Re-parse in-memory tag bytes, honoring classic (Halo CE / Halo 2) format.
///
/// Classic tags serialize with reversed signatures (`!MLB`/`BMAL`, no `BLAM`
/// at 0x3C) and are not self-describing, so `TagFile::read_from_bytes` fails on
/// them — the JSON layout for `group_tag` must be supplied out of band. Used by
/// the undo/redo journal, whose snapshots come straight from
/// `TagFile::write_to_bytes` (which writes classic format for classic tags).
pub fn read_tag_from_bytes(
    bytes: &[u8],
    game: Option<GameId>,
    definitions_root: Option<&Path>,
    group_tag: u32,
) -> Result<TagFile> {
    read_tag_bytes(bytes, group_tag, || {
        let game = game.context("classic tag requires a detected game profile")?;
        let definitions_root =
            definitions_root.context("classic tag requires a definitions root")?;
        classic_layout_path(definitions_root, game, group_tag)
    })
}

/// Read tag bytes in whichever form they are: Halo 5 against its bundled
/// layout, classic (Halo CE / Halo 2) against the layout file
/// `classic_layout` finds, which only a classic tag asks for, and otherwise
/// as a self-describing tag.
fn read_tag_bytes(
    bytes: &[u8],
    group_tag: u32,
    classic_layout: impl FnOnce() -> Result<PathBuf>,
) -> Result<TagFile> {
    if blam_tags::tag_files::single_tag_file_halo5::looks_like_halo5(bytes) {
        return read_halo5_with_layout(bytes, group_tag);
    }
    if ClassicHeader::parse(bytes).is_some() {
        let def_path = classic_layout()?;
        // Shared, not copied: a classic tag writes no `blay`, so its layout's
        // guid is never written and every tag of the group can read
        // through the one cached build.
        let (layout, _) = TagLayout::from_json_shared(&def_path)
            .with_context(|| format!("failed to load classic layout {}", def_path.display()))?;
        return read_classic_tag_file(bytes, layout)
            .map_err(|error| anyhow::anyhow!("failed to decode classic tag: {error}"));
    }
    TagFile::read_from_bytes(bytes).map_err(Into::into)
}

fn read_loose_tag(
    path: &Path,
    entry: &TagEntry,
    game: Option<GameId>,
    definitions_root: &Path,
    how: super::store::Use,
) -> Result<Arc<TagFile>> {
    // Work drawing from open tags reads the document instead, shared; any
    // other read is the tag store's (TAG-LOAD step 2).
    match super::reads::note_read(path) {
        Some(open) => Ok(open),
        None => super::store::read(path, how, |bytes| parse_loose_tag(bytes, entry, game, definitions_root)),
    }
}

fn parse_loose_tag(
    bytes: &[u8],
    entry: &TagEntry,
    game: Option<GameId>,
    definitions_root: &Path,
) -> Result<TagFile> {
    // The layout file is looked for only when reading failed (TAG-LOAD W2):
    // a `stat` per classic tag read was 1.2 % of a Halo 2 level load, and a
    // missing definition still gets its own message.
    let mut layout = None;
    let read = read_tag_bytes(bytes, entry.group_tag, || {
        let game = game.context(
            "classic Halo CE / Halo 2 tags require a detected game profile to locate definitions",
        )?;
        let group_name = entry.group_name.as_deref().with_context(|| {
            format!(
                "no group definition for {} in definitions/{game}/",
                format_group_tag(entry.group_tag)
            )
        })?;
        let def_path = definitions_root
            .join(game.as_str())
            .join(format!("{group_name}.json"));
        layout = Some(def_path.clone());
        Ok(def_path)
    });
    match (read, layout) {
        (Err(_), Some(def_path)) if !def_path.is_file() => {
            if !definitions_root.is_dir() {
                anyhow::bail!(
                    "{}",
                    crate::core::bundled::definitions_missing_message(definitions_root)
                );
            }
            anyhow::bail!(
                "no group definition for {} at {}",
                format_group_tag(entry.group_tag),
                def_path.display()
            );
        }
        (read, _) => read,
    }
}

/// Like classic tags, extracted Halo 5 tags use external JSON definitions. No
/// game is detected for them, so these are always the bundled ones.
fn read_halo5_with_layout(bytes: &[u8], group_tag: u32) -> Result<TagFile> {
    let names = TagNameIndex::halo5().context("missing Halo 5 definitions")?;
    let name = names
        .name_for(group_tag)
        .context("missing Halo 5 group definition")?;
    let path = crate::core::bundled::locate_definitions_root()
        .join(crate::core::format::HALO5_DEFINITIONS)
        .join(format!("{name}.json"));
    // Shared, not copied: a Halo 5 tag patches its native file and writes
    // no `blay`.
    let (layout, meta) = TagLayout::from_json_shared(path)?;
    blam_tags::tag_files::single_tag_file_halo5::read_halo5_tag_file(bytes, layout, meta.tag)
}

fn read_non_classic_tag(path: &Path) -> Result<TagFile> {
    if let Ok(file) = File::open(path) {
        // Up to 64 bytes however many reads it takes: one `read` may return
        // fewer, which would let a classic tag past the check below.
        let mut header = Vec::with_capacity(64);
        file.take(64).read_to_end(&mut header)?;
        let read = header.len();
        if blam_tags::tag_files::single_tag_file_halo5::looks_like_halo5(&header) {
            let group = super::tree::halo5_group_for_path(path)
                .context("Halo 5 tags are identified by their group extension")?;
            return read_halo5_with_layout(&std::fs::read(path)?, group);
        }
        if read >= 64 && ClassicHeader::parse(&header).is_some() {
            anyhow::bail!(
                "classic Halo CE / Halo 2 tags require opening an editing-kit tags folder so Baboon can detect the game profile"
            );
        }
    }
    TagFile::read(path).map_err(Into::into)
}

/// Validates a selected `blob_index.dat` and returns its cache directory.
pub fn normalize_blob_index_path(path: &Path) -> Result<PathBuf> {
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if !file_name.eq_ignore_ascii_case("blob_index.dat") {
        anyhow::bail!("expected blob_index.dat, got {}", path.display());
    }
    path.parent()
        .map(Path::to_path_buf)
        .with_context(|| format!("{} has no parent directory", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::TagFieldData;
    use crate::core::bundled::locate_definitions_root;
    use crate::core::document::apply::apply_field_edit;

    #[test]
    fn a_chunk_number_reads_whatever_the_letter_case() {
        assert_eq!(chunk_number(Path::new("pakchunk7-Windows.utoc")), 7);
        assert_eq!(chunk_number(Path::new("PakChunk7-Windows.utoc")), 7);
        assert_eq!(chunk_number(Path::new("mymod_P.utoc")), u32::MAX);
    }

    /// A mod's directory index can name anything; a multi-byte character
    /// across the prefix length is left alone rather than sliced through.
    #[test]
    fn a_non_ascii_path_across_the_prefix_length_is_kept_rather_than_panicking() {
        assert_eq!(strip_tags_root("Tagsé/x"), "Tagsé/x");
        assert_eq!(strip_tags_root("Meteorite/Content/Tagsé"), "Tagsé");
        assert_eq!(strip_tags_root("tags/objects/a"), "objects/a");
        assert_eq!(strip_tags_root("Meteorite/Content/Tags/b"), "b");
        assert_eq!(strip_tags_root("é"), "é");
    }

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

    #[test]
    fn a_backup_is_recognised_wherever_it_sits() {
        for path in [
            "D:/Paks/pakchunk0.utoc.baboon-duplicate-backup",
            "D:/Paks/pakchunk0.utoc.baboon-duplicate-backup-7",
            "D:/Paks/pakchunk0.utoc.baboon-duplicate-backup.manifest.json",
            "D:/Paks/~mods/mymod_P.utoc.previous",
            "D:/Paks/~mods/.baboon-export-900-1/mymod_P.utoc",
        ] {
            assert!(is_container_backup(Path::new(path)), "{path}");
        }
        for path in [
            "D:/Paks/pakchunk0.utoc",
            "D:/Paks/~mods/mymod_P.utoc",
            "D:/Paks/~mods/baboon-export/mymod_P.utoc",
        ] {
            assert!(!is_container_backup(Path::new(path)), "{path}");
        }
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
        assert!(ClassicHeader::parse(&bytes).is_some(), "{definition} is not classic");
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
        parse_loose_tag(&bytes, &entry, Some(GameId::HaloCe), defs).expect("reads with its layout");
        let empty = crate::core::test_kits::unique_temp_dir("classic-no-layout");
        std::fs::create_dir_all(empty.join("haloce_mcc")).unwrap();
        let error = format!("{:#}", parse_loose_tag(&bytes, &entry, Some(GameId::HaloCe), &empty).unwrap_err());
        assert!(error.starts_with("no group definition for mode at "), "{error}");
        let gone = empty.join("not_there");
        let error = format!("{:#}", parse_loose_tag(&bytes, &entry, Some(GameId::HaloCe), &gone).unwrap_err());
        assert_eq!(error, crate::core::bundled::definitions_missing_message(&gone));
        let _ = std::fs::remove_dir_all(&empty);
    }

    /// Undo and redo snapshot a document as `write_to_bytes` and restore it
    /// through `read_tag_from_bytes`. A classic (Halo CE / Halo 2) document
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
        let snapshot = tag.write_to_bytes().expect("snapshot");

        assert!(
            TagFile::read_from_bytes(&snapshot).is_err(),
            "the MCC reader cannot parse a classic snapshot"
        );
        assert!(
            crate::core::source::read_tag_from_bytes(&snapshot, None, None, group).is_err(),
            "a classic snapshot needs the game to find its layout"
        );
        let restored = crate::core::source::read_tag_from_bytes(
            &snapshot,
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
        assert_eq!(restored.write_to_bytes().unwrap(), snapshot);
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
