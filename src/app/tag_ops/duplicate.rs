//! Tag duplication workflows.
//! Both kinds read, write and read back on a worker, from what the UI thread
//! hands it, and register the copy once it is there. A loose tag's file is
//! copied beside it; a Campaign Evolved duplicate changes a mounted IoStore
//! container in place, so it holds that container's write lease meanwhile.

use super::*;
use super::new_tag::WHOLE_ROW;
use crate::app::mods::container_write::remake_reader;
use crate::core::created_tags::{CreatedTagOrigin, package_id_for};
use crate::core::group_folders::TagNaming;
use crate::core::source::{KitTagRow, row_of, store};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use blam_tags::TagHandle;
use blam_tags::iostore::parse_ublock_stem;

use crate::core::created_tags::{create_duplicate_backup, reset_readonly_and_remove, write_create_new};

#[derive(Clone, Debug)]
struct ContainerDuplicatePaths {
    package: String,
    uasset: String,
    ubulk: String,
    display: String,
}

#[derive(Clone)]
struct ContainerDuplicateWorkerInput {
    root: PathBuf,
    containers: Vec<crate::core::source::MountedContainer>,
    target_container: usize,
    /// The game of the workspace, which names the groups of its tags.
    game: Option<GameId>,
    /// The `.ubulk` being copied, in the target container.
    source_rel_path: String,
    /// Its `.uasset`, by the path the mount recorded rather than one
    /// reassembled from the payload's name.
    wrapper: ResolvedUasset,
    /// What the resolution actually settled on, carried so a failure names it.
    diagnostics: DuplicateDiagnostics,
    group_tag: u32,
    group_name: String,
    body: DuplicateBody,
    paths: ContainerDuplicatePaths,
    target_label: String,
    is_mod: bool,
    /// Chunks the target held before this write, captured on the UI thread
    /// against the same archive handle the worker validates. Recorded as the
    /// copy's provenance, and later the proof that lets it be deleted.
    entry_count_before: u32,
    /// The tag being copied, for the ledger's own record.
    source_display: String,
}

/// Validate one duplicate leaf and its browser-visible destination.
///
/// The same helper is used by loose and Campaign Evolved duplicate dialogs so
/// all writes share the same Windows-safe, case-insensitive naming contract.
pub(in crate::app) fn validate_duplicate_leaf_name<'a>(
    raw: &str,
    naming: TagNaming,
    destination_display: &str,
    existing_display_paths: impl IntoIterator<Item = &'a str>,
) -> Result<String, String> {
    let name = validate_leaf(raw, naming, "Tag names", "Enter a new tag name")?;
    let name = name.as_str();
    // Compared in place, without case: the source can list some 24,000 paths,
    // and lowering a copy of each was an allocation apiece per duplicate.
    if existing_display_paths
        .into_iter()
        .any(|path| path.eq_ignore_ascii_case(destination_display))
    {
        return Err("A tag with that name already exists in this source".to_owned());
    }
    Ok(name.to_owned())
}

/// The character rules every user-named leaf shares — tags and container
/// folders alike.
///
/// Extracted so the two cannot drift: a folder rejected as a tag name is a
/// folder no tag could ever be created inside, and both end up as a directory
/// node in a pak's index and as a path component on disk during extraction.
/// `noun` heads the messages (`"Tag names"`); `empty_message` is used verbatim,
/// because "enter a new tag name" and "enter a folder name" are the one place
/// the two callers genuinely differ.
pub(in crate::app) fn validate_leaf_characters(
    raw: &str,
    noun: &str,
    empty_message: &str,
) -> Result<String, String> {
    validate_leaf(raw, TagNaming::Extension, noun, empty_message)
}

/// [`validate_leaf_characters`] for a tag `naming` names: a 1999 tag's name
/// may hold a dot, there being no extension to mistake it for, and has to fit
/// its file header.
pub(in crate::app) fn validate_leaf(
    raw: &str,
    naming: TagNaming,
    noun: &str,
    empty_message: &str,
) -> Result<String, String> {
    if raw.chars().any(|character| character.is_ascii_control()) {
        return Err(format!("{noun} cannot contain control characters"));
    }
    if raw.ends_with([' ', '.']) {
        return Err(format!("{noun} cannot end with a space or dot"));
    }
    let name = raw.trim();
    if name.is_empty() {
        return Err(empty_message.to_owned());
    }
    if name == "." || name == ".." {
        return Err(format!("{noun} cannot be . or .."));
    }
    if tag_path::from_input(name).contains(tag_path::SEPARATOR) {
        return Err("Names cannot contain / or \\. Use Move to choose another folder.".to_owned());
    }
    if naming == TagNaming::Extension && name.contains('.') {
        return Err(format!("{noun} cannot contain a dot or extension"));
    }
    // The separators were refused above, with their own reason.
    if name.chars().any(crate::core::tag_path::is_windows_invalid_file_char) {
        return Err(format!("{noun} cannot contain a Windows-illegal character"));
    }
    if is_windows_reserved_name(name) {
        return Err("That name is reserved by Windows".to_owned());
    }
    if naming == TagNaming::GroupFolder {
        crate::core::group_folders::check_name(name)?;
    }
    Ok(name.to_owned())
}

pub(in crate::app) fn duplicate_display_path(source_display: &str, leaf: &str, naming: TagNaming) -> String {
    let (stem, extension) = naming.split(source_display);
    let parent = tag_path::parent(stem).unwrap_or("");
    let file = match extension {
        Some(extension) => format!("{leaf}.{extension}"),
        None => leaf.to_owned(),
    };
    tag_path::join(parent, &file)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct DuplicateDialogParts {
    pub(in crate::app) prefill: String,
    pub(in crate::app) fixed_parent: String,
    pub(in crate::app) extension: String,
}

pub(in crate::app) fn duplicate_dialog_parts(display: &str, naming: TagNaming) -> DuplicateDialogParts {
    let (stem, extension) = naming.split(display);
    let extension = extension.unwrap_or_default().to_owned();
    let leaf = tag_path::name(stem);
    let fixed_parent = tag_path::parent(stem).unwrap_or_default().to_owned();
    DuplicateDialogParts {
        prefill: format!("{leaf}_copy"),
        fixed_parent,
        extension,
    }
}

/// Every display path the source lists, borrowed: what a new name must not
/// collide with.
fn source_entries_display_paths(source: Option<&LoadedSourceData>) -> impl Iterator<Item = &str> {
    source
        .into_iter()
        .flat_map(|source| source.entries.iter().chain(source.all_entries.iter()))
        .map(|entry| entry.display_path.as_str())
}

fn exact_container_provider(entry: &TagEntry) -> Result<(usize, String), String> {
    match &entry.location {
        TagEntryLocation::Container {
            container,
            rel_path,
        } => Ok((*container, rel_path.clone())),
        _ => Err("Not a Campaign Evolved container tag".to_owned()),
    }
}

/// The `.uasset` wrapper a container tag's `.ubulk` payload belongs to, as the
/// mount recorded it.
#[derive(Clone, Debug)]
pub(in crate::app) struct ResolvedUasset {
    /// Which mounted container actually carries the wrapper.
    pub(in crate::app) container: usize,
    /// The path in its **original case**. The IoStore directory index is
    /// case-sensitive, so this string is only ever one taken from a real entry
    /// — never one this code assembled.
    pub(in crate::app) rel_path: String,
    /// How it was found, for the diagnostic.
    pub(in crate::app) how: &'static str,
}

/// Find the `.uasset` wrapper paired with a `.ubulk` payload.
///
/// Swapping the extension on the payload path and reading that is right almost
/// always and wrong in exactly the cases that matter. A container's directory
/// index is matched byte-for-byte, and the two entries do not have to agree on
/// case: a mod ships no directory index at all, so its paths are *recovered* —
/// from a base container's index when the chunk id is known there, and
/// otherwise from the Zen header's own package name, which carries whatever
/// casing the cook wrote. `objects/characters/Marine/marine-biped.ubulk` and
/// `objects/characters/marine/marine-biped.uasset` are the same package to
/// Unreal (chunk ids hash the lowercased name) and two different keys to the
/// container index — so the swapped string resolves to nothing, in every
/// container, and the copy fails with "path not found".
///
/// So ask the indexes that recorded the real paths first, and only fall back to
/// assembling one. Nothing assembled is ever handed to a read: each step
/// returns a string taken from an entry that exists.
pub(in crate::app) fn resolve_source_uasset(
    containers: &[crate::core::source::MountedContainer],
    packages: &crate::core::source::ContainerPackageIndex,
    target: usize,
    ubulk_rel_path: &str,
) -> Result<ResolvedUasset, String> {
    resolve_source_uasset_in(&MountedPaths(containers), packages, target, ubulk_rel_path)
}

/// The directory-index questions [`resolve_source_uasset`] asks of the mount.
///
/// A seam, so the resolution order can be tested against containers whose
/// `.uasset` and `.ubulk` entries deliberately disagree on case — which is the
/// whole bug, and which no container Baboon can synthesise reproduces, since
/// the only writer available emits no directory index at all.
pub(in crate::app) trait ContainerPaths {
    fn count(&self) -> usize;
    /// Whether `path` is in this container's directory index, matched exactly.
    fn contains(&self, container: usize, path: &str) -> bool;
    /// The container's own spelling of `path`, matched without case.
    fn find_ignoring_case(&self, container: usize, path: &str) -> Option<String>;
}

struct MountedPaths<'a>(&'a [crate::core::source::MountedContainer]);

impl ContainerPaths for MountedPaths<'_> {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn contains(&self, container: usize, path: &str) -> bool {
        self.0
            .get(container)
            .is_some_and(|mounted| mounted.archive.contains(path))
    }

    fn find_ignoring_case(&self, container: usize, path: &str) -> Option<String> {
        self.0
            .get(container)?
            .archive
            .entries()
            .iter()
            .find(|entry| entry.path.eq_ignore_ascii_case(path))
            .map(|entry| entry.path.clone())
    }
}

pub(in crate::app) fn resolve_source_uasset_in(
    containers: &dyn ContainerPaths,
    packages: &crate::core::source::ContainerPackageIndex,
    target: usize,
    ubulk_rel_path: &str,
) -> Result<ResolvedUasset, String> {
    let assembled = ubulk_rel_path
        .strip_suffix(".ubulk")
        .map(|stem| format!("{stem}.uasset"))
        .ok_or("Source container path is not a .ubulk")?;

    // 1. What indexing recorded. `ContainerPackageIndex` is keyed by the
    //    lowercased `/game/...` package name and stores the original-case
    //    container path, which is exactly the provenance this needs.
    if let Some(package) = crate::core::source::container_package_name(&assembled)
        && let Some((container, rel_path)) = packages.lookup(&package)
        && containers.contains(container, rel_path)
    {
        return Ok(ResolvedUasset {
            container,
            rel_path: rel_path.to_owned(),
            how: "package index",
        });
    }

    // 2. The exact swapped path in the container that provides the payload.
    if containers.contains(target, &assembled) {
        return Ok(ResolvedUasset {
            container: target,
            rel_path: assembled,
            how: "same container",
        });
    }

    // 3. and 4. The same path spelt differently, in the providing container
    //    first and then in the layers beneath it — an older mod that shipped a
    //    payload without its wrapper leaves the base game's copy as the only
    //    one there is.
    let search =
        std::iter::once(target).chain(lower_priority_container_indices(target, containers.count()));
    for index in search {
        if let Some(rel_path) = containers.find_ignoring_case(index, &assembled) {
            return Ok(ResolvedUasset {
                container: index,
                rel_path,
                how: if index == target {
                    "same container, different case"
                } else {
                    "lower-priority container"
                },
            });
        }
    }
    Err(format!(
        "No .uasset wrapper for {ubulk_rel_path} in any mounted container (looked for \
         {assembled}, in any case)"
    ))
}

/// Everything a duplicate resolved before it wrote anything, so a failure
/// report names what was actually used rather than what was displayed.
#[derive(Clone, Debug)]
pub(in crate::app) struct DuplicateDiagnostics {
    pub(in crate::app) display_path: String,
    pub(in crate::app) source_container: usize,
    pub(in crate::app) source_container_label: String,
    pub(in crate::app) source_utoc: PathBuf,
    pub(in crate::app) source_ubulk: String,
    pub(in crate::app) source_uasset: String,
    pub(in crate::app) source_uasset_container: String,
    pub(in crate::app) source_uasset_how: &'static str,
    pub(in crate::app) source_package: String,
    pub(in crate::app) package_basename: String,
    pub(in crate::app) destination_package: String,
    pub(in crate::app) destination_uasset: String,
    pub(in crate::app) destination_ubulk: String,
}

impl std::fmt::Display for DuplicateDiagnostics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "duplicate: shown as {shown}\n  source container: #{index} {label} ({utoc})\n  \
             payload: {ubulk}\n  wrapper: {uasset} (in {wrapper_container}, via \
             {how})\n  package: {package} (basename {basename})\n  destination package: \
             {destination}\n  destination wrapper: {destination_uasset}\n  destination payload: \
             {destination_ubulk}",
            shown = self.display_path,
            index = self.source_container,
            label = self.source_container_label,
            utoc = self.source_utoc.display(),
            ubulk = self.source_ubulk,
            uasset = self.source_uasset,
            wrapper_container = self.source_uasset_container,
            how = self.source_uasset_how,
            package = self.source_package,
            basename = self.package_basename,
            destination = self.destination_package,
            destination_uasset = self.destination_uasset,
            destination_ubulk = self.destination_ubulk,
        )
    }
}

fn container_duplicate_paths(
    source_rel_path: &str,
    source_display: &str,
    destination_leaf: &str,
) -> Result<ContainerDuplicatePaths, String> {
    let source_file = source_rel_path
        .rsplit('/')
        .next()
        .ok_or("Source container path is empty")?;
    let (_, group_name) =
        parse_ublock_stem(source_file).ok_or("Source path is not a tagged .ubulk package")?;
    let parent = source_rel_path
        .rsplit_once('/')
        .map(|(parent, _)| parent)
        .unwrap_or("");
    let stem = format!("{destination_leaf}-{group_name}");
    let ubulk = if parent.is_empty() {
        format!("{stem}.ubulk")
    } else {
        format!("{parent}/{stem}.ubulk")
    };
    let uasset = ubulk
        .strip_suffix(".ubulk")
        .map(|stem| format!("{stem}.uasset"))
        .ok_or("Destination path is not a .ubulk")?;
    // `uasset` always carries its extension here, so this cannot refuse.
    let package = super::container_rel_to_package_path(&uasset)
        .ok_or("Container asset path has no supported extension")?;
    Ok(ContainerDuplicatePaths {
        package,
        uasset,
        ubulk,
        // Lowercased as a mount lowercases every container display path, so
        // the duplicate reads the same now as after the next reload, and exact
        // display-path comparisons find it. The container paths above keep
        // the user's case, which the pak's index needs.
        display: duplicate_display_path(source_display, &destination_leaf.to_ascii_lowercase(), TagNaming::Extension),
    })
}

fn container_logical_path(rel_path: &str) -> Option<String> {
    let after = crate::core::tag_path::strip_prefix_ignore_ascii_case(rel_path, "Meteorite/Content/Tags/")
        .or_else(|| crate::core::tag_path::strip_prefix_ignore_ascii_case(rel_path, "Tags/"))
        .or_else(|| crate::core::tag_path::strip_prefix_ignore_ascii_case(rel_path, "Meteorite/Content/"))?;
    let source_file = after.rsplit('/').next()?;
    let (tag_name, _group_longname) = parse_ublock_stem(source_file)?;
    let directory = after.rsplit_once('/').map_or("", |(directory, _)| directory);
    Some(tag_path::join(&tag_path::from_unreal(directory), tag_name).to_ascii_lowercase())
}

pub(in crate::app) fn container_duplicate_index_key(group_tag: u32, rel_path: &str) -> Option<String> {
    container_logical_path(rel_path)
        .map(|logical| crate::core::source::container_ref_key(group_tag, &logical))
}

/// What a duplicate writes as the tag body, made into bytes on its worker.
#[derive(Clone)]
enum DuplicateBody {
    /// The tag as stored, byte for byte.
    Stored,
    /// The open document's tag with its unsaved edits, shared.
    Edited(Arc<TagFile>),
}

impl DuplicateBody {
    /// `document`'s tag when it has unsaved edits, else the stored one. Reads
    /// the document, never changes it.
    fn of(document: Option<&TagDocument>) -> Self {
        match document.filter(|document| document.dirty.is_set()) {
            Some(document) => Self::Edited(document.share().0),
            None => Self::Stored,
        }
    }

    /// Whether [`Self::into_bytes`] would succeed, asked without serializing:
    /// the error it would return otherwise.
    fn check_writable(&self) -> Result<(), String> {
        match self {
            Self::Stored => Ok(()),
            Self::Edited(tag) => tag
                .check_writable()
                .map_err(|error| format!("Could not serialize current edits: {error}")),
        }
    }

    /// The bytes to write; `read_stored` reads the stored tag's.
    fn into_bytes(self, read_stored: impl FnOnce() -> Result<Vec<u8>, String>) -> Result<Vec<u8>, String> {
        match self {
            Self::Stored => read_stored(),
            Self::Edited(tag) => tag
                .write_to_bytes()
                .map_err(|error| format!("Could not serialize current edits: {error}")),
        }
    }
}

fn loose_duplicate_destination(source_path: &Path, new_leaf: &str, naming: TagNaming) -> Result<PathBuf, String> {
    let parent = source_path
        .parent()
        .ok_or("Source tag has no parent directory")?;
    let mut filename = std::ffi::OsString::from(new_leaf);
    if naming == TagNaming::Extension
        && let Some(extension) = source_path.extension()
    {
        filename.push(".");
        filename.push(extension);
    }
    Ok(parent.join(filename))
}

fn loose_duplicate_entry(
    source: &TagSource,
    source_entry: &TagEntry,
    source_names: &TagNameIndex,
    destination: &Path,
    new_leaf: &str,
) -> Result<TagEntry, String> {
    match source {
        TagSource::LooseFolder { root, .. } => {
            crate::core::source::loose_file_entry(root, destination, source_names)
                .map_err(|error| format!("Could not register duplicate: {error:#}"))?
                .ok_or_else(|| "The copied file is not a recognized tag".to_owned())
        }
        TagSource::SingleFile { .. } => Ok(TagEntry {
            key: file_entry_key(destination),
            display_path: duplicate_display_path(&source_entry.display_path, new_leaf, TagNaming::of(source.game())),
            group_tag: source_entry.group_tag,
            group_name: source_entry.group_name.clone(),
            location: TagEntryLocation::LooseFile(destination.to_path_buf()),
        }),
        _ => Err("Loose duplicate source is no longer available".to_owned()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ContainerDuplicateCompletion {
    Failed,
    KitClosed,
    Apply,
}

/// Route a finished duplicate on whether its workspace is still **open** —
/// deliberately not on whether the kit's generation still matches.
///
/// The bytes are already in the pak by the time this runs, and a pak rewrite
/// takes seconds; anything the user does meanwhile that bumps the generation
/// (saving another tag, revealing an entry, stashing an edit) would otherwise
/// discard a duplicate that succeeded on disk, leaving it invisible until the
/// whole source is reloaded. Provenance is re-validated against the live source
/// instead, which is the question that actually matters.
fn classify_container_duplicate_completion(
    succeeded: bool,
    kit_open: bool,
) -> ContainerDuplicateCompletion {
    if !succeeded {
        ContainerDuplicateCompletion::Failed
    } else if !kit_open {
        ContainerDuplicateCompletion::KitClosed
    } else {
        ContainerDuplicateCompletion::Apply
    }
}

/// Which mounted container currently provides `target_utoc`.
///
/// Resolved by path, not by the index the job started with. That index is only a
/// position in the mounted list and anything that remounts can reorder it, while
/// the `.utoc` a worker actually wrote to is an identity that cannot drift.
/// Checking the recorded slot first keeps the common case a single comparison.
///
/// This replaces the generation stamp as the staleness test. Refusing to
/// register a copy that is already in the pak does not undo anything — it just
/// hides the tag until the whole source is reloaded — so the question worth
/// asking is "where is that container now", not "has anything changed".
pub(in crate::app) fn container_index_for_utoc(
    source: Option<&LoadedSourceData>,
    recorded_index: usize,
    target_utoc: &Path,
) -> Option<usize> {
    let TagSource::IoStoreContainerSet { containers, .. } = &source?.source else {
        return None;
    };
    if containers
        .get(recorded_index)
        .is_some_and(|target| target.utoc_path == target_utoc)
    {
        return Some(recorded_index);
    }
    containers
        .iter()
        .position(|target| target.utoc_path == target_utoc)
}

/// Where a container duplicate landed: the container written into, the new
/// package, its `.uasset` and `.ubulk` paths there, and whether that
/// container is a mod rather than one the game ships.
#[derive(Clone, Copy)]
struct DuplicatePlacement<'a> {
    target_container: usize,
    package: &'a str,
    uasset_path: &'a str,
    ubulk_path: &'a str,
    is_mod: bool,
}

fn apply_container_duplicate_source_state(
    source: &mut LoadedSourceData,
    placement: DuplicatePlacement<'_>,
    entry: &TagEntry,
    pending_folders: &[String],
) -> Result<(), String> {
    let DuplicatePlacement { target_container, package, uasset_path, ubulk_path, is_mod } = placement;
    let group_tag = entry.group_tag;
    {
        let TagSource::IoStoreContainerSet {
            index,
            packages,
            shipped,
            ..
        } = &mut source.source
        else {
            return Err("Duplicate completed against a non-container source".to_owned());
        };
        let index_key = container_duplicate_index_key(group_tag, ubulk_path)
            .ok_or("Duplicate completed with an invalid container destination path")?;
        Arc::make_mut(index).insert(index_key, target_container, ubulk_path.to_owned());
        Arc::make_mut(packages).insert(
            package.to_owned(),
            target_container,
            uasset_path.to_owned(),
        );
        if !is_mod {
            Arc::make_mut(shipped).insert(ubulk_path, target_container);
        }
    }

    // Sorted, not pushed (upsert_entry keeps a container's list in
    // `natural_key` order): the browser draws a folder in entry-vector order,
    // so a pushed copy would land at the bottom of its folder instead of
    // beside the tag it was duplicated from. What it refers to is recorded by
    // the caller through `Kit::set_tag_row`, so a reference build running now
    // hears of the copy too.
    source.upsert_entry(entry.clone(), pending_folders);
    Ok(())
}

fn lower_priority_container_indices(target: usize, count: usize) -> impl Iterator<Item = usize> {
    (0..target.min(count)).rev()
}

/// Read the effective wrapper without changing the provider of the tag body.
///
/// The path comes from [`resolve_source_uasset`], which asks the mount's own
/// indexes rather than assembling one — so the read is against a path that
/// exists, in the case the container spells it.
fn read_effective_wrapper(
    containers: &[crate::core::source::MountedContainer],
    resolved: &ResolvedUasset,
) -> Result<Vec<u8>, String> {
    containers
        .get(resolved.container)
        .ok_or_else(|| "Container provenance is stale".to_owned())?
        .archive
        .read(&resolved.rel_path)
        .map_err(|error| {
            format!(
                "Could not read the paired asset {} : {error}",
                resolved.rel_path
            )
        })
}

pub(in crate::app) fn backup_paths_text(backup: &DuplicateBackupPaths) -> String {
    format!(
        "{} (manifest {})",
        backup.utoc.display(),
        backup.manifest.display()
    )
}

/// What the worker of a loose duplicate works from.
struct LooseDuplicateJob {
    source: TagSource,
    /// Which of its kit's sources that is ([`Kit::source_session`]).
    session: u64,
    names: TagNameIndex,
    game: Option<GameId>,
    original: TagEntry,
    original_file: PathBuf,
    body: DuplicateBody,
    destination: PathBuf,
    new_leaf: String,
}

/// A loose tag's copy, written and read back.
pub(in crate::app) struct LooseDuplicate {
    /// The kit's source the copy was made in.
    session: u64,
    /// The display path of the tag that was copied.
    original: String,
    file: PathBuf,
    entry: TagEntry,
    /// The copy as its file has it.
    written: TagHandle,
    row: KitTagRow,
}

fn run_loose_duplicate(job: LooseDuplicateJob) -> Result<LooseDuplicate, String> {
    let LooseDuplicateJob { source, session, names, game, original, original_file, body, destination, new_leaf } = job;
    let bytes = body.into_bytes(|| {
        fs::read(&original_file).map_err(|error| format!("Could not read {}: {error}", original_file.display()))
    })?;
    write_create_new(&destination, &bytes)?;
    let read_back = || -> Result<(TagEntry, TagHandle), String> {
        let entry = loose_duplicate_entry(&source, &original, &names, &destination, &new_leaf)?;
        super::refactor::take_file_name(&source, &entry, &original_file)?;
        let written =
            read_entry_handle(&source, &entry).map_err(|error| format!("Could not read the copy back: {error:#}"))?;
        Ok((entry, written))
    };
    match read_back() {
        Ok((entry, written)) => {
            let row = row_of(&written, entry.group_tag, game, WHOLE_ROW);
            Ok(LooseDuplicate { session, original: original.display_path, file: destination, entry, written, row })
        }
        Err(error) => {
            reset_readonly_and_remove(&destination);
            Err(error)
        }
    }
}

impl Baboon {
    pub(in crate::app) fn begin_duplicate_tag(&mut self) {
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        let Some(state) = self.dialogs.get::<RenameTagState>() else {
            return;
        };
        let key = state.key.clone();
        let raw_name = state.new_path_input.clone();
        let old_display = state.old_display.clone();
        let Some(entry) = self.model.entry_for_key(&key).cloned() else {
            self.model.warning("Tag is no longer in the source");
            return;
        };
        let naming = TagNaming::of(self.model.source_game());
        let destination_display = duplicate_display_path(&old_display, raw_name.trim(), naming);
        let new_leaf =
            match validate_duplicate_leaf_name(
                &raw_name,
                naming,
                &destination_display,
                source_entries_display_paths(self.model.source()),
            ) {
                Ok(name) => name,
                Err(error) => {
                    self.model.error(error);
                    return;
                }
            };
        match entry.location {
            TagEntryLocation::LooseFile(_) => {
                self.dialogs.close::<RenameTagState>();
                if let Err(error) = self.start_loose_duplicate(&entry, &new_leaf) {
                    self.model.error(error);
                }
            }
            TagEntryLocation::Container { .. } => {
                self.dialogs.close::<RenameTagState>();
                self.dialogs.open(ContainerDuplicateConfirm {
                    kit: self.model.active_kit_id(),
                    key,
                    destination_leaf: new_leaf,
                });
            }
            TagEntryLocation::Monolithic { .. } | TagEntryLocation::NewContainer { .. } => {
                self.model.warning("Only loose-file and Campaign Evolved container tags can be duplicated");
            }
        }
    }

    /// Copy the loose tag at `entry` to `new_leaf` beside it, on a worker.
    fn start_loose_duplicate(&mut self, entry: &TagEntry, new_leaf: &str) -> Result<(), String> {
        let TagEntryLocation::LooseFile(original_file) = &entry.location else {
            return Err("Only loose-file tags can use the loose duplicate path".to_owned());
        };
        let kit = &self.model.kits[self.model.active];
        let source = kit.source.as_ref().ok_or("No tag source is loaded")?;
        let destination = loose_duplicate_destination(original_file, new_leaf, TagNaming::of(source.game))?;
        let job = LooseDuplicateJob {
            source: source.source.clone(),
            session: kit.source_session,
            names: source.names.clone(),
            game: source.game,
            original: entry.clone(),
            original_file: original_file.clone(),
            body: DuplicateBody::of(kit.parsed_tags.get(&entry.key)),
            destination,
            new_leaf: new_leaf.to_owned(),
        };
        let stamp = self.model.kit_stamp();
        self.model.info(format!("Duplicating {}…", entry.display_path));
        self.spawn_job(
            move || WorkerMessage::LooseDuplicateFinished { stamp, result: run_loose_duplicate(job).map(Box::new) },
            move |error| WorkerMessage::LooseDuplicateFinished {
                stamp,
                result: Err(format!("The duplicate crashed: {error}")),
            },
        );
        Ok(())
    }

    /// Applies `WorkerMessage::LooseDuplicateFinished`. The copy is on disk
    /// whatever became of the workspace; it is shown only in the one it was
    /// made in, with the source it was made from still loaded.
    pub(in crate::app) fn handle_loose_duplicate_finished(
        &mut self,
        stamp: KitStamp,
        result: Result<Box<LooseDuplicate>, String>,
    ) {
        let done = match result {
            Ok(done) => *done,
            Err(error) => {
                self.model.error(error);
                return;
            }
        };
        let LooseDuplicate { session, original, file, entry, written, row } = done;
        // By source, not by generation: any entry that came or went while the
        // worker wrote moves that, and the copy belongs in the list all the same.
        let kit_index =
            self.model.kit_index(stamp.kit).filter(|&index| self.model.kits[index].source_session == session);
        if let Some(kit_index) = kit_index {
            self.register_created_tag(kit_index, &entry, written, row);
            // Expand and scroll to the copy so it is visible beside the tag it
            // came from, rather than only selected somewhere in a collapsed
            // tree; but not in a workspace the user moved away from.
            if self.model.active == kit_index {
                self.reveal_in_browser(&entry.key);
            }
        }
        self.model.info(format!("Duplicated {original} → {}", file.display()));
    }

    pub(in crate::app) fn start_container_duplicate(
        &mut self,
        kit: KitId,
        key: &str,
        destination_leaf: &str,
        ctx: &egui::Context,
    ) {
        if !self.focus_navigation_kit(kit) {
            self.model.warning("The workspace this duplicate came from is closed");
            return;
        }
        if self.tag_ops.container_write_running(kit) {
            self.model.warning("A Campaign Evolved write is already running for this workspace");
            return;
        }
        let Some(entry) = self.model.entry_for_key(key).cloned() else {
            self.model.warning("Tag is no longer in the source");
            return;
        };
        let (target_container, source_rel_path) = match exact_container_provider(&entry) {
            Ok(provider) => provider,
            Err(error) => {
                self.model.error(error);
                return;
            }
        };
        let paths = match container_duplicate_paths(
            &source_rel_path,
            &entry.display_path,
            destination_leaf,
        ) {
            Ok(paths) => paths,
            Err(error) => {
                self.model.error(error);
                return;
            }
        };
        if let Err(error) = validate_duplicate_leaf_name(
            destination_leaf,
            TagNaming::Extension,
            &paths.display,
            source_entries_display_paths(self.model.source()),
        ) {
            self.model.error(error);
            return;
        }
        // What the worker reads and writes is decided here, against the mount
        // as it stands. Resolving the wrapper before the worker starts is what
        // lets a failure be reported with the paths that were actually used
        // rather than the ones that were displayed.
        let (
            root,
            containers,
            game,
            target_utoc,
            target_label,
            is_mod,
            entry_count_before,
            body,
            wrapper,
            diagnostics,
        ) = {
            let Some(source) = self.model.source() else {
                self.model.warning("No source is loaded");
                return;
            };
            let TagSource::IoStoreContainerSet {
                root,
                containers,
                packages,
                ..
            } = &source.source
            else {
                self.model.warning("Source is not a Campaign Evolved container source");
                return;
            };
            let Some(target) = containers.get(target_container) else {
                self.model.warning("Container provenance is stale");
                return;
            };
            let resolved = match resolve_source_uasset(
                containers,
                packages,
                target_container,
                &source_rel_path,
            ) {
                Ok(resolved) => resolved,
                Err(error) => {
                    self.model.error(error);
                    return;
                }
            };
            let body = DuplicateBody::of(self.model.kits[self.model.active].parsed_tags.get(key));
            // Refused here, before the lease, if the edits cannot be written:
            // the worker's own serialize then cannot fail.
            if let Err(error) = body.check_writable() {
                self.model.error(error);
                return;
            }
            let diagnostics = DuplicateDiagnostics {
                display_path: entry.display_path.clone(),
                source_container: target_container,
                source_container_label: target.chunk_label.clone(),
                source_utoc: target.utoc_path.clone(),
                source_ubulk: source_rel_path.clone(),
                source_uasset: resolved.rel_path.clone(),
                source_uasset_container: containers
                    .get(resolved.container)
                    .map(|mounted| mounted.chunk_label.clone())
                    .unwrap_or_else(|| "unknown".to_owned()),
                source_uasset_how: resolved.how,
                source_package: crate::core::source::container_package_name(&resolved.rel_path)
                    .unwrap_or_else(|| "unknown".to_owned()),
                package_basename: resolved
                    .rel_path
                    .rsplit('/')
                    .next()
                    .unwrap_or(&resolved.rel_path)
                    .to_owned(),
                destination_package: paths.package.clone(),
                destination_uasset: paths.uasset.clone(),
                destination_ubulk: paths.ubulk.clone(),
            };
            (
                root.clone(),
                containers.clone(),
                source.game,
                target.utoc_path.clone(),
                target.chunk_label.clone(),
                target.is_mod,
                target.archive.chunk_count(),
                body,
                resolved,
                diagnostics,
            )
        };
        // The in-place writer appends to the `.ucas` and swaps the `.utoc` by
        // rename, neither of which needs a mapping released — and it reads
        // chunks through the mapping while it works, so releasing would break
        // it. The lease is still taken: it refuses a second write to the same
        // container, and it remounts the Unreal package workspace afterwards,
        // whose parsed copy of the TOC the swap makes stale.
        let lease = match self
            .acquire_container_write_lease(&target_utoc, ContainerWriteMode::AppendInPlace)
        {
            Ok(lease) => lease,
            Err(failure) => {
                self.model.error(failure.to_string());
                return;
            }
        };
        let lease_id = self.park_container_write_lease(lease);
        let stamp = KitStamp {
            kit,
            generation: self.model.kits[self.model.active].generation,
        };
        self.tag_ops.container_duplicate_running.insert(kit);
        self.model.info(format!("Duplicating {} in {}…", entry.display_path, target_label));
        let input = ContainerDuplicateWorkerInput {
            root,
            containers,
            target_container,
            game,
            source_rel_path,
            wrapper,
            diagnostics,
            group_tag: entry.group_tag,
            group_name: entry
                .group_name
                .as_deref()
                .map_or_else(|| format_group_tag(entry.group_tag), str::to_owned),
            body,
            paths,
            target_label,
            is_mod,
            entry_count_before,
            source_display: entry.display_path,
        };
        // Through spawn_worker so the lease always comes back: a panicking
        // write used to send nothing, leaving the container leased for good.
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::ContainerDuplicateFinished {
                stamp,
                lease: lease_id,
                result: run_container_duplicate(input).map(Box::new),
            },
            // A crash cannot say how far it got; taken as landed, a write
            // that did not happen costs the Unreal workspace a remount, while
            // one taken as unchanged that did would leave it reading a stale TOC.
            move |error| WorkerMessage::ContainerDuplicateFinished {
                stamp,
                lease: lease_id,
                result: Err(InPlaceWriteFailure::after_write(error)),
            },
        );
    }

    pub(in crate::app) fn handle_container_duplicate_finished(
        &mut self,
        stamp: KitStamp,
        lease: ContainerLeaseId,
        result: Result<ContainerDuplicateResult, InPlaceWriteFailure>,
        ctx: &egui::Context,
    ) {
        // Taken and settled before anything else can return early. A write that
        // landed changed the container's `.utoc`, so the Unreal package
        // workspace's parsed copy of it is stale either way, including when a
        // step after the write is what failed.
        if let Some(lease) = self.take_container_write_lease(lease) {
            let outcome = InPlaceWriteFailure::outcome(result.as_ref().err());
            self.release_container_write_lease(lease, outcome, ctx);
        }
        let kit_index = self.model.kit_index(stamp.kit);
        let completion =
            classify_container_duplicate_completion(result.is_ok(), kit_index.is_some());
        self.tag_ops.container_duplicate_running.remove(&stamp.kit);
        if completion == ContainerDuplicateCompletion::Failed {
            if let Err(failure) = &result {
                self.model.error(failure.message.clone());
                self.dialogs.open(OperationNotice {
                    title: if failure.landed { "Duplicated — reload the source" } else { "Duplicate failed" }
                        .to_owned(),
                    message: if failure.landed {
                        format!("{}\n\nReload the source to see the copy.", failure.message)
                    } else {
                        failure.message.clone()
                    },
                    failure_note: (!failure.landed).then_some(OperationNotice::CONTAINER_UNCHANGED),
                });
            }
            return;
        }
        let result = match result {
            Ok(result) => result,
            Err(_) => unreachable!("failed duplicate was handled above"),
        };
        // Recorded before anything else, and before anything can return: this
        // is the only evidence that Baboon authored the copy, and without it the
        // tag can never be deleted again -- nor recognised by an export as new
        // content rather than as an edit to whatever it was copied from. The
        // copy is in the pak whatever has happened to the workspace, and the
        // ledger is app-wide.
        self.tag_ops.created_tags.record(result.record.clone());
        let ledger_error = self.tag_ops.created_tags.save().err();
        let Some(kit_index) = kit_index else {
            // The workspace closed while the pak was being rewritten. The copy
            // is on disk and will be there on the next load; there is no
            // workspace left to show it in, and no status bar that belongs to it.
            return;
        };
        // Where the container this was written to sits *now*. The tag is in the
        // pak either way, so the only thing that can genuinely stop it being
        // registered is the workspace no longer holding that container at all.
        let Some(target_container) = container_index_for_utoc(
            self.model.kits[kit_index].source.as_ref(),
            result.target_container,
            &result.target_utoc,
        ) else {
            self.model.warning(format!(
                "Duplicated into {}, but this workspace no longer has that container mounted — \
                 reload the source to see it. Backup: {}",
                result.target_label,
                backup_paths_text(&result.backup)
            ));
            self.note_ledger_error(ledger_error.as_deref());
            return;
        };
        let mut result = result;
        result.target_container = target_container;
        // The entry addresses its provider positionally, so it has to be
        // corrected alongside the result it was built from.
        if let TagEntryLocation::Container { container, .. } = &mut result.entry.location {
            *container = target_container;
        }
        let display_for_notice = result.entry.display_path.clone();
        // Read before the source borrow: the tree rebuild below has to re-apply
        // the workspace's pending folders, and `source` holds `kits[kit_index]`.
        let folder_seeds = self.model.kits[kit_index].folder_seeds();
        let (tag_key, version) = {
            let Some(source) = self.model.kits[kit_index].source.as_mut() else {
                self.model.warning("Duplicate completed after its source was unloaded");
                self.note_ledger_error(ledger_error.as_deref());
                return;
            };
            let TagSource::IoStoreContainerSet { containers, .. } = &mut source.source else {
                self.model.warning("Duplicate completed against a non-container source");
                self.note_ledger_error(ledger_error.as_deref());
                return;
            };
            if result.target_container >= containers.len() {
                self.model.warning("Duplicate completed with stale container provenance");
                self.note_ledger_error(ledger_error.as_deref());
                return;
            }
            if let Err(error) = apply_container_duplicate_source_state(
                source,
                DuplicatePlacement {
                    target_container: result.target_container,
                    package: &result.package,
                    uasset_path: &result.uasset_path,
                    ubulk_path: &result.ubulk_path,
                    is_mod: result.is_mod,
                },
                &result.entry,
                &folder_seeds,
            ) {
                self.model.error(error);
                self.note_ledger_error(ledger_error.as_deref());
                return;
            }
            // Swapped in only once the indexes and entries name the copy, so a
            // refused update leaves the old handle and the old state together.
            if let TagSource::IoStoreContainerSet { containers, .. } = &mut source.source
                && let Some(target) = containers.get_mut(result.target_container)
            {
                target.archive = result.archive;
            }
            remake_reader(source);
            let name = store::tag_file_name(&source.source, &result.entry);
            (store::tag_key(&source.tags, &result.entry), source.tags.store().backend().tag_version(&name))
        };
        let entry = result.entry;
        let key = entry.key.clone();
        // Stashed straight away, so the copy is in the next Export Mod whether
        // or not anyone edits it. The document stays clean: the bytes are
        // already in the container. A tag that will not re-serialize is simply
        // not stashed — the copy itself is fine, and it is stashed again the
        // moment it is edited.
        if let Ok(bytes) = result.tag.write_to_bytes() {
            self.stash_authored_tag(kit_index, &entry, result.package.clone(), bytes, 0.0);
        }
        let kit = &mut self.model.kits[kit_index];
        kit.entries_changed();
        // Through the kit rather than straight into the index, so a reference
        // build running now carries the copy into the index it installs
        // instead of dropping it.
        kit.set_tag_row(&key, result.row);
        self.open_written_tag(kit_index, &key, TagHandle { tag: Arc::new(result.tag), key: tag_key, version });
        // Expand and scroll to the copy, but only when its workspace is the one
        // on screen: revealing forces Folders mode and clears the filter, which
        // has no business happening in a workspace the user moved away from.
        if self.model.active == kit_index {
            self.reveal_in_browser(&key);
        }
        // A review left open while this ran is now describing a stash that has
        // one more tag in it than it is showing.
        self.refresh_open_mod_review(kit_index);
        // The copy exists and works; only Baboon's record of it failed to
        // persist. It is in the ledger for this session, and after a restart
        // a delete still works while the container backups remain.
        let ledger_note = ledger_error.as_ref().map(|error| {
            format!(
                "Baboon's record of this copy was not saved ({error}); after a restart it can \
                 only be deleted while its container backups remain."
            )
        });
        let mut message = format!(
            "{} → {}\n\nWritten into {}.\nThe UTOC and UCAS changed; the sibling PAK did \
             not.\nBackup: {}",
            // The tag path it was copied from, not the internal browser key.
            result.record.source_display,
            display_for_notice,
            result.target_label,
            backup_paths_text(&result.backup)
        );
        if let Some(note) = &ledger_note {
            message.push_str("\n\n");
            message.push_str(note);
        }
        self.dialogs.open(OperationNotice {
            title: "Tag duplicated".to_owned(),
            message,
            failure_note: None,
        });
        self.model.set_status(match ledger_note {
            Some(note) => Status::warning(format!(
                "Duplicated into {} (UTOC/UCAS changed; PAK unchanged), but {note} Backup: {}",
                result.target_label,
                backup_paths_text(&result.backup)
            )),
            None => Status::info(format!(
                "Duplicated into {} (UTOC/UCAS changed; PAK unchanged). Backup: {}",
                result.target_label,
                backup_paths_text(&result.backup)
            )),
        });
    }
}

fn run_container_duplicate(
    mut input: ContainerDuplicateWorkerInput,
) -> Result<ContainerDuplicateResult, InPlaceWriteFailure> {
    // Out of the input, so that the document's tag is let go of as soon as it
    // is serialized: an edit while it is held copies the whole tag.
    let body = std::mem::replace(&mut input.body, DuplicateBody::Stored);
    let target = input
        .containers
        .get(input.target_container)
        .ok_or_else(|| InPlaceWriteFailure::unwritten("Container provenance is stale"))?;
    let wrapper =
        read_effective_wrapper(&input.containers, &input.wrapper).map_err(InPlaceWriteFailure::unwritten)?;
    let body_bytes = body
        .into_bytes(|| {
            target.archive.read(&input.source_rel_path).map_err(|error| {
                format!("Could not read {} from {}: {error}", input.source_rel_path, target.chunk_label)
            })
        })
        .map_err(InPlaceWriteFailure::unwritten)?;
    TagFile::read_from_bytes(&body_bytes).map_err(|error| {
        InPlaceWriteFailure::unwritten(format!("Could not parse duplicate body before mutation: {error}"))
    })?;
    let backup = create_duplicate_backup(&target.utoc_path).map_err(InPlaceWriteFailure::unwritten)?;
    let archive = target.archive.clone();
    let request = blam_tags::iostore::container::writer::InPlaceTagDuplicate {
        source_uasset: &wrapper,
        tag_bytes: &body_bytes,
        destination_package_path: &input.paths.package,
        destination_uasset_path: &input.paths.uasset,
        destination_ubulk_path: &input.paths.ubulk,
    };
    if let Err(error) = blam_tags::iostore::container::writer::duplicate_tag_in_place_with(
        &archive,
        &target.utoc_path,
        &request,
    ) {
        // The resolved paths ride along: a report that says only "path not
        // found" leaves nobody able to tell which path was looked for or where.
        return Err(InPlaceWriteFailure::unwritten(format!(
            "Duplicate into {} failed: {error}. Backup kept at {}\n\n{}",
            input.target_label,
            backup_paths_text(&backup),
            input.diagnostics
        )));
    }
    let reopened = crate::core::source::reopen_container_archive(
        &input.root,
        &input.containers,
        input.target_container,
    )
    .map_err(|error| {
        InPlaceWriteFailure::after_write(format!(
            "Duplicate wrote {}, but reopening failed: {error}. Backup kept at {}",
            input.target_label,
            backup_paths_text(&backup)
        ))
    })?;
    let new_body = reopened.read(&input.paths.ubulk).map_err(|error| {
        InPlaceWriteFailure::after_write(format!(
            "Duplicate wrote {}, but the new body could not be read: {error}. Backup kept at {}",
            input.target_label,
            backup_paths_text(&backup)
        ))
    })?;
    let tag = TagFile::read_from_bytes(&new_body).map_err(|error| {
        InPlaceWriteFailure::after_write(format!(
            "Duplicate wrote {}, but the new body could not be parsed: {error}. Backup kept at {}",
            input.target_label,
            backup_paths_text(&backup)
        ))
    })?;
    let row = row_of(&tag, input.group_tag, input.game, WHOLE_ROW);
    let chunk_label = target.chunk_label.clone();
    let entry = TagEntry {
        key: crate::core::source::container_entry_key(&chunk_label, &input.paths.ubulk),
        display_path: input.paths.display.clone(),
        group_tag: input.group_tag,
        group_name: Some(crate::core::source::intern_group_name(&input.group_name)),
        location: TagEntryLocation::Container {
            container: input.target_container,
            rel_path: input.paths.ubulk.clone(),
        },
    };
    let record = CreatedTagRecord {
        utoc_path: target.utoc_path.clone(),
        chunk_label,
        package_id: package_id_for(&input.paths.package),
        package_path: input.paths.package.clone(),
        uasset_path: input.paths.uasset.clone(),
        ubulk_path: input.paths.ubulk.clone(),
        display_path: input.paths.display.clone(),
        group_tag: input.group_tag,
        source_display: input.source_display,
        container_entry_count_before: input.entry_count_before,
        // A duplicate is content Baboon added, so deleting it takes away only
        // what Baboon put there.
        origin: CreatedTagOrigin::Authored,
        created_unix_secs: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or_default(),
    };
    Ok(ContainerDuplicateResult {
        target_container: input.target_container,
        target_utoc: target.utoc_path.clone(),
        archive: Arc::new(reopened),
        entry,
        tag,
        row,
        package: input.paths.package,
        uasset_path: input.paths.uasset,
        ubulk_path: input.paths.ubulk,
        target_label: input.target_label,
        is_mod: input.is_mod,
        backup,
        record,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::source::ContainerPackageIndex;

    /// A duplicate whose workspace closed while the pak was rewritten is still
    /// recorded: the copy is in the pak, and the ledger row is the only proof
    /// Baboon made it -- without it the copy can never be deleted.
    #[test]
    fn a_duplicate_that_lands_after_its_workspace_closed_is_still_recorded() {
        const UTOC: &str = "C:/Game/Paks/pakchunk240-Windows.utoc";
        const UBULK: &str = "Meteorite/Content/Tags/objects/copy-biped.ubulk";
        let dir = crate::core::test_kits::unique_temp_dir("duplicate-ledger");
        let utoc = dir.join("mod.utoc");
        blam_tags::iostore::container::writer::write_package_mod_container(&[], &utoc).expect("an empty container");
        let archive = Arc::new(blam_tags::iostore::IoStoreArchive::open(&utoc).expect("it opens"));

        let mut app = crate::app::loose_fixture::app();
        app.tag_ops.created_tags = CreatedTagLedger::default();
        let record = CreatedTagRecord {
            utoc_path: PathBuf::from(UTOC),
            chunk_label: "pakchunk240-Windows".to_owned(),
            package_path: "/Game/Tags/objects/copy-biped".to_owned(),
            package_id: 7,
            uasset_path: "Meteorite/Content/Tags/objects/copy-biped.uasset".to_owned(),
            ubulk_path: UBULK.to_owned(),
            display_path: "objects\\copy.biped".to_owned(),
            group_tag: 0x6269_7064,
            source_display: "objects\\original.biped".to_owned(),
            container_entry_count_before: 4096,
            origin: CreatedTagOrigin::Authored,
            created_unix_secs: 1,
        };
        let lease = app
            .acquire_container_write_lease(Path::new(UTOC), crate::app::mods::container_write::ContainerWriteMode::AppendInPlace)
            .expect("a lease");
        let lease = app.park_container_write_lease(lease);
        let stamp = KitStamp { kit: KitId(u64::MAX), generation: 0 };
        let tag = TagFile::new(crate::app::loose_fixture::definition("halo3_mcc", "biped")).expect("a biped");
        let result = ContainerDuplicateResult {
            target_container: 0,
            target_utoc: PathBuf::from(UTOC),
            archive,
            entry: TagEntry {
                key: format!("ublock:pakchunk240-Windows:{UBULK}"),
                display_path: "objects\\copy.biped".to_owned(),
                group_tag: 0x6269_7064,
                group_name: None,
                location: TagEntryLocation::Container { container: 0, rel_path: UBULK.to_owned() },
            },
            tag,
            row: KitTagRow::default(),
            package: "/Game/Tags/objects/copy-biped".to_owned(),
            uasset_path: "Meteorite/Content/Tags/objects/copy-biped.uasset".to_owned(),
            ubulk_path: UBULK.to_owned(),
            target_label: "pakchunk240-Windows".to_owned(),
            is_mod: false,
            backup: DuplicateBackupPaths { utoc: dir.join("backup.utoc"), manifest: dir.join("backup.json") },
            record,
        };
        app.handle_container_duplicate_finished(stamp, lease, Ok(result), &crate::app::loose_fixture::ctx());

        assert!(
            app.tag_ops.created_tags.find(Path::new(UTOC), UBULK).is_some(),
            "the copy is in the pak with no record that Baboon made it"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stand-in for the mount's directory indexes: one `Vec` of paths per
    /// container, matched exactly the way `IoStoreArchive` matches them.
    struct FakePaths(Vec<Vec<&'static str>>);

    impl ContainerPaths for FakePaths {
        fn count(&self) -> usize {
            self.0.len()
        }

        fn contains(&self, container: usize, path: &str) -> bool {
            self.0
                .get(container)
                .is_some_and(|paths| paths.contains(&path))
        }

        fn find_ignoring_case(&self, container: usize, path: &str) -> Option<String> {
            self.0
                .get(container)?
                .iter()
                .find(|entry| entry.eq_ignore_ascii_case(path))
                .map(|entry| (*entry).to_owned())
        }
    }

    const MARINE_UBULK: &str =
        "Meteorite/Content/Tags/objects/characters/Marine/marine-biped.ubulk";
    const MARINE_UASSET: &str =
        "Meteorite/Content/Tags/objects/characters/Marine/marine-biped.uasset";

    #[test]
    fn the_indexed_wrapper_wins_over_the_one_that_would_be_assembled() {
        // The package index records what mounting saw. Even when swapping the
        // extension happens to produce a path that also exists, the recorded
        // one is the answer, because it is the one provenance can vouch for.
        let mut packages = ContainerPackageIndex::default();
        packages.insert(
            "/game/tags/objects/characters/marine/marine-biped".to_owned(),
            1,
            MARINE_UASSET.to_owned(),
        );
        let containers = FakePaths(vec![vec![], vec![MARINE_UBULK, MARINE_UASSET]]);
        let resolved =
            resolve_source_uasset_in(&containers, &packages, 1, MARINE_UBULK).expect("resolved");
        assert_eq!(resolved.rel_path, MARINE_UASSET);
        assert_eq!(resolved.container, 1);
        assert_eq!(resolved.how, "package index");
    }

    #[test]
    fn a_wrapper_spelt_with_different_case_is_still_found() {
        // The Marine case. The payload's folder is `Marine`, the wrapper's is
        // `marine` — the same package to Unreal, whose chunk ids hash the
        // lowercased name, and two different keys to a container directory
        // index, which is matched byte for byte. Swapping the extension
        // produces a path no container holds.
        const WRAPPER: &str =
            "Meteorite/Content/Tags/objects/characters/marine/marine-biped.uasset";
        let containers = FakePaths(vec![vec![MARINE_UBULK, WRAPPER]]);
        let resolved = resolve_source_uasset_in(
            &containers,
            &ContainerPackageIndex::default(),
            0,
            MARINE_UBULK,
        )
        .expect("resolved despite the case difference");
        assert_eq!(resolved.rel_path, WRAPPER);
        assert_eq!(resolved.how, "same container, different case");
    }

    #[test]
    fn a_mod_carrying_only_the_payload_falls_back_to_the_layer_beneath_it() {
        // Mounted last-wins, so the mod at index 1 provides the tag; the only
        // wrapper there is is the game's own, one layer down.
        let containers = FakePaths(vec![vec![MARINE_UBULK, MARINE_UASSET], vec![MARINE_UBULK]]);
        let resolved = resolve_source_uasset_in(
            &containers,
            &ContainerPackageIndex::default(),
            1,
            MARINE_UBULK,
        )
        .expect("resolved through the lower layer");
        assert_eq!(resolved.container, 0);
        assert_eq!(resolved.how, "lower-priority container");
    }

    #[test]
    fn a_stale_package_index_entry_does_not_win() {
        // The index says container 2 has it; container 2 does not. A recorded
        // path that no longer resolves is provenance that has gone stale, and
        // trusting it would fail the read with the index's answer rather than
        // finding the copy that is actually there.
        let mut packages = ContainerPackageIndex::default();
        packages.insert(
            "/game/tags/objects/characters/marine/marine-biped".to_owned(),
            2,
            MARINE_UASSET.to_owned(),
        );
        let containers = FakePaths(vec![vec![MARINE_UBULK, MARINE_UASSET], vec![], vec![]]);
        let resolved =
            resolve_source_uasset_in(&containers, &packages, 0, MARINE_UBULK).expect("resolved");
        assert_eq!(resolved.container, 0);
        assert_eq!(resolved.how, "same container");
    }

    #[test]
    fn a_missing_wrapper_says_what_it_looked_for() {
        let containers = FakePaths(vec![vec![MARINE_UBULK]]);
        let error = resolve_source_uasset_in(
            &containers,
            &ContainerPackageIndex::default(),
            0,
            MARINE_UBULK,
        )
        .expect_err("nothing carries the wrapper");
        assert!(error.contains(MARINE_UASSET), "{error}");
        assert!(error.contains("in any case"), "{error}");
    }

    #[test]
    fn the_destination_is_built_from_the_source_path_not_the_display_path() {
        // The display path is lowercased and dotted (`objects/characters/marine
        // /marine.biped`); the container path is neither. The destination has
        // to inherit the container's folder, in the container's case, or the
        // copy lands in a folder the container does not have.
        let paths = container_duplicate_paths(
            MARINE_UBULK,
            "objects\\characters\\marine\\marine.biped",
            "marine_copy",
        )
        .expect("built");
        assert_eq!(
            paths.ubulk,
            "Meteorite/Content/Tags/objects/characters/Marine/marine_copy-biped.ubulk"
        );
        assert_eq!(
            paths.uasset,
            "Meteorite/Content/Tags/objects/characters/Marine/marine_copy-biped.uasset"
        );
        assert_eq!(
            paths.package,
            "/Game/Tags/objects/characters/Marine/marine_copy-biped"
        );
        assert_eq!(paths.display, "objects\\characters\\marine\\marine_copy.biped");
    }

    #[test]
    fn the_content_root_is_stripped_however_it_is_capitalised() {
        for rel in [
            "Meteorite/Content/Tags/objects/x-biped.ubulk",
            "meteorite/content/Tags/objects/x-biped.ubulk",
            "METEORITE/CONTENT/Tags/objects/x-biped.ubulk",
        ] {
            assert_eq!(
                super::super::container_rel_to_package_path(rel).as_deref(),
                Some("/Game/Tags/objects/x-biped"),
                "{rel}"
            );
        }
    }

    #[test]
    fn the_diagnostic_names_every_path_a_report_would_need() {
        let diagnostics = DuplicateDiagnostics {
            display_path: "objects\\characters\\marine\\marine.biped".to_owned(),
            source_container: 3,
            source_container_label: "pakchunk0-WinGDK".to_owned(),
            source_utoc: PathBuf::from("D:/Game/Paks/pakchunk0-WinGDK.utoc"),
            source_ubulk: MARINE_UBULK.to_owned(),
            source_uasset: MARINE_UASSET.to_owned(),
            source_uasset_container: "pakchunk0-WinGDK".to_owned(),
            source_uasset_how: "package index",
            source_package: "/game/tags/objects/characters/marine/marine-biped".to_owned(),
            package_basename: "marine-biped.uasset".to_owned(),
            destination_package: "/Game/Tags/objects/characters/Marine/marine_copy-biped"
                .to_owned(),
            destination_uasset: "…/marine_copy-biped.uasset".to_owned(),
            destination_ubulk: "…/marine_copy-biped.ubulk".to_owned(),
        };
        let text = diagnostics.to_string();
        for expected in [
            "objects\\characters\\marine\\marine.biped",
            "pakchunk0-WinGDK",
            "pakchunk0-WinGDK.utoc",
            MARINE_UBULK,
            MARINE_UASSET,
            "package index",
            "/game/tags/objects/characters/marine/marine-biped",
            "marine-biped.uasset",
            "/Game/Tags/objects/characters/Marine/marine_copy-biped",
        ] {
            assert!(text.contains(expected), "missing {expected} in:\n{text}");
        }
    }

    fn temp_fixture(label: &str) -> PathBuf {
        crate::core::test_kits::unique_temp_path(&format!("duplicate-{label}"))
    }

    fn test_tag() -> TagFile {
        TagFile::new(crate::app::test_definition_path(
            "halo4_mcc/camera_track.json",
        ))
        .unwrap()
    }

    fn test_entry(key: &str, display_path: &str, group_tag: u32) -> TagEntry {
        TagEntry {
            key: key.to_owned(),
            display_path: display_path.to_owned(),
            group_tag,
            group_name: Some("camera_track".into()),
            location: TagEntryLocation::Container {
                container: 0,
                rel_path: format!("Meteorite/Content/Tags/{display_path}.ubulk"),
            },
        }
    }

    fn container_source(entries: Vec<TagEntry>) -> LoadedSourceData {
        crate::app::tag_ops::container_test_source("C:/duplicate-test/Paks", entries)
    }

    #[test]
    fn duplicate_name_validation_rejects_invalid_and_reserved_leaves() {
        let existing = ["objects\\source.model".to_owned()];
        for invalid in [
            "", " ", ".", "..", "foo.bar", r"foo\bar", "foo/bar", "foo<bar", "foo*bar", "foo ",
            "foo\t", "CON", "com1", "LPT9",
        ] {
            assert!(
                validate_duplicate_leaf_name(invalid, TagNaming::Extension, "objects\\new.model", existing.iter().map(String::as_str)).is_err(),
                "{invalid:?} should be rejected"
            );
        }
        assert_eq!(
            validate_duplicate_leaf_name(" new", TagNaming::Extension, "objects\\new.model", existing.iter().map(String::as_str)).unwrap(),
            "new"
        );
    }

    #[test]
    fn duplicate_name_validation_is_case_insensitive_and_includes_source() {
        let existing = [
            "Objects\\Source.model".to_owned(),
            "objects\\existing.model".to_owned(),
        ];
        assert!(
            validate_duplicate_leaf_name("existing", TagNaming::Extension, "OBJECTS\\EXISTING.model", existing.iter().map(String::as_str)).is_err()
        );
        assert!(validate_duplicate_leaf_name("Source", TagNaming::Extension, "objects\\Source.model", existing.iter().map(String::as_str)).is_err());
    }

    #[test]
    fn duplicate_dialog_prefills_copy_and_keeps_parent_and_extension_fixed() {
        assert_eq!(
            duplicate_dialog_parts("Objects\\Old-Biped.BIPED", TagNaming::Extension),
            DuplicateDialogParts {
                prefill: "Old-Biped_copy".to_owned(),
                fixed_parent: "Objects".to_owned(),
                extension: "BIPED".to_owned(),
            }
        );
    }

    #[test]
    fn duplicate_bytes_keep_stored_bytes_and_do_not_mutate_document_state() {
        let stored = b"stored bytes with original layout";
        let read_stored = || Ok(stored.to_vec());
        assert_eq!(DuplicateBody::of(None).into_bytes(read_stored).unwrap(), stored);

        let clean_tag = test_tag();
        let clean_document = TagDocument::clean(clean_tag);
        assert_eq!(DuplicateBody::of(Some(&clean_document)).into_bytes(read_stored).unwrap(), stored);

        let dirty_tag = test_tag();
        let dirty_document = TagDocument::modified(dirty_tag);
        let before = dirty_document.tag().write_to_bytes().unwrap();
        let revision = dirty_document.dirty.revision();
        let body = DuplicateBody::of(Some(&dirty_document));
        assert!(matches!(&body, DuplicateBody::Edited(tag) if std::ptr::eq(&**tag, dirty_document.tag())), "the document's tag, shared");
        let copied = body.into_bytes(|| panic!("the stored tag is not read")).unwrap();
        assert_eq!(copied, before);
        assert!(dirty_document.dirty.is_set());
        assert_eq!(dirty_document.dirty.revision(), revision);
        assert_eq!(dirty_document.tag().write_to_bytes().unwrap(), before);
    }

    #[test]
    fn loose_duplicate_destination_and_create_new_preserve_extension_bytes_and_collision() {
        let root = temp_fixture("loose-create-new");
        let parent = root.join("Objects");
        fs::create_dir_all(&parent).unwrap();
        let source = parent.join("Old.BIPED");
        let destination = loose_duplicate_destination(&source, "New_copy", TagNaming::Extension).unwrap();
        assert_eq!(destination, parent.join("New_copy.BIPED"));

        let existing = b"keep this destination";
        fs::write(&destination, existing).unwrap();
        assert!(write_create_new(&destination, b"must not replace").is_err());
        assert_eq!(fs::read(&destination).unwrap(), existing);

        reset_readonly_and_remove(&destination);
        let copied = b"exact duplicate bytes\0\x01";
        write_create_new(&destination, copied).unwrap();
        assert_eq!(fs::read(&destination).unwrap(), copied);

        let source_entry = TagEntry {
            key: "file:source".to_owned(),
            display_path: "Old.BIPED".to_owned(),
            group_tag: test_tag().header.group_tag,
            group_name: Some("camera_track".into()),
            location: TagEntryLocation::LooseFile(source.clone()),
        };
        let duplicate_entry = loose_duplicate_entry(
            &TagSource::SingleFile {
                path: source,
            },
            &source_entry,
            &TagNameIndex::default(),
            &destination,
            "New_copy",
        )
        .unwrap();
        assert_eq!(duplicate_entry.group_tag, source_entry.group_tag);
        assert!(matches!(
            duplicate_entry.location,
            TagEntryLocation::LooseFile(ref path) if path == &destination
        ));

        reset_readonly_and_remove(&destination);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn container_duplicate_paths_preserve_parent_and_group_suffix() {
        let paths = container_duplicate_paths(
            "Meteorite/Content/Tags/Objects/old-biped.ubulk",
            "objects\\old.model",
            "new_copy",
        )
        .unwrap();
        assert_eq!(
            paths.uasset,
            "Meteorite/Content/Tags/Objects/new_copy-biped.uasset"
        );
        assert_eq!(
            paths.ubulk,
            "Meteorite/Content/Tags/Objects/new_copy-biped.ubulk"
        );
        assert_eq!(paths.package, "/Game/Tags/Objects/new_copy-biped");
        assert_eq!(paths.display, "objects\\new_copy.model");
    }

    /// The duplicate's display path is lowercase, as a mount gives it, while
    /// the container paths keep the case the user typed.
    #[test]
    fn a_container_duplicates_display_path_is_lowercase_like_a_mount() {
        let paths = container_duplicate_paths(
            "Meteorite/Content/Tags/Objects/old-biped.ubulk",
            "objects\\old.biped",
            "Marine_Copy",
        )
        .unwrap();
        assert_eq!(paths.display, "objects\\marine_copy.biped");
        assert_eq!(paths.ubulk, "Meteorite/Content/Tags/Objects/Marine_Copy-biped.ubulk");
    }

    #[test]
    fn container_duplicate_index_strips_group_suffix_and_keeps_original_rel_path() {
        let rel_path = "Meteorite/Content/Tags/Objects/new_copy-biped.ubulk";
        let group_tag = u32::from_be_bytes(*b"bipd");
        let logical = container_logical_path(rel_path).unwrap();
        assert_eq!(logical, "objects\\new_copy");
        assert_ne!(logical, "objects\\new_copy-biped");

        let mut index = crate::core::source::ContainerTagIndex::default();
        let key = container_duplicate_index_key(group_tag, rel_path).unwrap();
        index.insert(key, 7, rel_path.to_owned());
        assert_eq!(
            index.lookup(group_tag, "objects\\new_copy"),
            Some((7, rel_path))
        );
        assert_eq!(
            index.lookup(group_tag, "OBJECTS\\NEW_COPY"),
            Some((7, rel_path))
        );
        assert_eq!(index.lookup(group_tag, "objects\\new_copy-biped"), None);
    }

    #[test]
    fn lower_provider_search_is_nearest_first() {
        assert_eq!(
            lower_priority_container_indices(4, 8).collect::<Vec<_>>(),
            vec![3, 2, 1, 0]
        );
        assert_eq!(
            lower_priority_container_indices(0, 8).collect::<Vec<_>>(),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn duplicate_completion_applies_whenever_the_workspace_is_still_open() {
        // The write is already on disk when this runs, and a pak rewrite takes
        // seconds — long enough for routine work to bump the kit's generation.
        // Only a closed workspace may drop the result.
        assert_eq!(
            classify_container_duplicate_completion(true, true),
            ContainerDuplicateCompletion::Apply
        );
        assert_eq!(
            classify_container_duplicate_completion(true, false),
            ContainerDuplicateCompletion::KitClosed
        );
        assert_eq!(
            classify_container_duplicate_completion(false, true),
            ContainerDuplicateCompletion::Failed
        );
    }

    #[test]
    fn a_container_that_is_no_longer_mounted_has_no_index() {
        let source = container_source(vec![]);
        let utoc = Path::new("C:/Game/Paks/pakchunk0-Windows.utoc");
        // A workspace that no longer holds the container a copy was written into
        // is the one case that genuinely cannot register it.
        assert_eq!(container_index_for_utoc(Some(&source), 0, utoc), None);
        assert_eq!(container_index_for_utoc(None, 0, utoc), None);
    }

    #[test]
    fn a_failed_duplicate_clears_its_guard_and_leaves_the_kit_as_it_was() {
        let mut app = Baboon::for_test();
        let utoc = PathBuf::from("/game/Paks/pakchunk0-WinGDK.utoc");
        let lease = app
            .acquire_container_write_lease(&utoc, crate::app::mods::container_write::ContainerWriteMode::AppendInPlace)
            .expect("a free container leases");
        let lease = app.park_container_write_lease(lease);
        let stamp = app.model.kit_stamp();
        app.tag_ops.container_duplicate_running.insert(stamp.kit);
        let parsed_before = app.model.kits[0].parsed_tags.len();
        let tabs_before = app.model.kits[0].open_tabs.clone();

        app.handle_container_duplicate_finished(
            stamp,
            lease,
            Err(InPlaceWriteFailure::unwritten("disk full")),
            &egui::Context::default(),
        );

        assert!(
            !app.tag_ops.container_duplicate_running.contains(&stamp.kit),
            "the duplicate guard was left set, so no other duplicate can start"
        );
        assert!(app.mods.container_write_leases.is_empty(), "the lease was given back");
        assert_eq!(app.model.status, "disk full");
        let notice = app.dialogs.get::<OperationNotice>().expect("a notice");
        assert_eq!(notice.title, "Duplicate failed");
        assert_eq!(notice.failure_note, Some(OperationNotice::CONTAINER_UNCHANGED));
        assert_eq!(app.model.kits[0].parsed_tags.len(), parsed_before, "a phantom document");
        assert_eq!(app.model.kits[0].open_tabs, tabs_before, "a phantom tab");
    }

    #[test]
    fn duplicate_completion_success_adds_clean_destination_and_preserves_dirty_source() {
        let group_tag = test_tag().header.group_tag;
        let source_entry = test_entry("source", "objects\\source.model", group_tag);
        let destination_entry = test_entry("destination", "objects\\new_copy.model", group_tag);
        let mut app = Baboon::for_test();
        app.install_loaded_source(container_source(vec![source_entry.clone()]));
        let source_document = TagDocument::modified(test_tag());
        let source_before = source_document.tag().write_to_bytes().unwrap();
        let source_revision = source_document.dirty.revision();
        app.model.kits[0].parsed_tags.insert(source_entry.key.clone(), source_document);

        let source = app.model.kits[0].source.as_mut().unwrap();
        apply_container_duplicate_source_state(
            source,
            DuplicatePlacement {
                target_container: 0,
                package: "/Game/Tags/Objects/new_copy-model",
                uasset_path: "Meteorite/Content/Tags/Objects/new_copy-model.uasset",
                ubulk_path: "Meteorite/Content/Tags/Objects/new_copy-model.ubulk",
                is_mod: false,
            },
            &destination_entry,
            &[],
        )
        .unwrap();
        let written = TagHandle {
            tag: Arc::new(test_tag()),
            key: store::tag_key(&source.tags, &destination_entry),
            version: blam_tags::TagVersion::File(TagFileStamp::unknown()),
        };
        app.open_written_tag(0, &destination_entry.key, written);

        let kit = &app.model.kits[0];
        let source = kit.source.as_ref().unwrap();
        assert_eq!(source.entries.len(), 2);
        let TagSource::IoStoreContainerSet { index, .. } = &source.source else {
            panic!("test source must be a container source");
        };
        assert_eq!(
            index.lookup(group_tag, "objects\\new_copy"),
            Some((0, "Meteorite/Content/Tags/Objects/new_copy-model.ubulk"))
        );
        let source_document = kit.parsed_tags.get(&source_entry.key).unwrap();
        assert!(source_document.dirty.is_set());
        assert_eq!(source_document.dirty.revision(), source_revision);
        assert_eq!(source_document.tag().write_to_bytes().unwrap(), source_before);
        let destination_document = kit.parsed_tags.get(&destination_entry.key).unwrap();
        assert!(!destination_document.dirty.is_set());
        assert!(kit.open_tabs.contains(&destination_entry.key));
        assert_eq!(
            kit.selected_key.as_deref(),
            Some(destination_entry.key.as_str())
        );
    }

    /// A loose duplicate copies the file as it is, opens as a saved tag, and is
    /// known to the kit at once: nothing has to read it again for a search or
    /// for the list of what refers to a tag.
    #[test]
    fn a_loose_duplicate_opens_saved_and_known_to_its_kit() {
        use crate::app::loose_fixture::{LooseKit, app, group_tag, pump_until, set_reference};
        let kit = LooseKit::new("loose-duplicate", "halo3_mcc");
        let render_model = group_tag("halo3_mcc", "render_model");
        kit.write_mcc("objects\\crate", "render_model", |_| {});
        let model = kit.write_mcc("objects\\crate", "model", |tag| {
            set_reference(tag, "render model", render_model, "objects\\crate")
        });
        let mut app = app();
        kit.install_indexed(&mut app);
        let original = app.model.kits[0].entry_for_key(&kit.key("objects\\crate.model")).cloned().expect("its entry");

        app.start_loose_duplicate(&original, "crate_copy").unwrap();
        pump_until(&mut app, "the copy", |app| !app.model.kits[0].parsed_tags.is_empty());

        let copy = kit.path("objects\\crate_copy.model");
        let key = kit.key("objects\\crate_copy.model");
        assert_eq!(fs::read(&copy).unwrap(), fs::read(&model).unwrap());
        app.publish_changes(&crate::app::loose_fixture::ctx());
        let opened = &app.model.kits[0];
        assert!(!opened.parsed_tags[&key].dirty.is_set() && opened.parsed_tags[&key].disk().is_some());
        assert_eq!(opened.selected_key.as_deref(), Some(key.as_str()));
        let entry = opened.entry_for_key(&key).expect("the copy is in the browser").clone();
        let saved = read_entry_handle(&opened.source.as_ref().unwrap().source, &entry).expect("the reader finds the copy");
        assert!(Arc::ptr_eq(&saved.tag, &opened.parsed_tags[&key].share().0));
        assert!(opened.values.is_complete(std::slice::from_ref(&entry)));
        let index = opened.source.as_ref().and_then(|source| source.reverse_dependencies.as_ref()).expect("indexed");
        assert!(index.dependents_for(render_model, "objects\\crate").iter().any(|referrer| referrer == key));

        // A second one of that name is refused, and leaves the first alone.
        app.start_loose_duplicate(&original, "crate_copy").unwrap();
        pump_until(&mut app, "the refusal", |app| app.model.status.is_error());
        assert_eq!(fs::read(&copy).unwrap(), fs::read(&model).unwrap());
    }

    #[test]
    fn duplicate_lands_beside_its_source_rather_than_at_the_end_of_the_folder() {
        // Folders are drawn in entry-vector order under the default Natural
        // sort, so a pushed copy would appear at the bottom of the folder —
        // which is what made a successful duplicate look like it never landed.
        let group_tag = test_tag().header.group_tag;
        let mut source = container_source(vec![
            test_entry("alpha", "objects\\alpha.model", group_tag),
            test_entry("source", "objects\\source.model", group_tag),
            test_entry("zulu", "objects\\zulu.model", group_tag),
        ]);
        let destination_entry = test_entry("destination", "objects\\source_copy.model", group_tag);

        apply_container_duplicate_source_state(
            &mut source,
            DuplicatePlacement {
                target_container: 0,
                package: "/Game/Tags/Objects/source_copy-model",
                uasset_path: "Meteorite/Content/Tags/Objects/source_copy-model.uasset",
                ubulk_path: "Meteorite/Content/Tags/Objects/source_copy-model.ubulk",
                is_mod: false,
            },
            &destination_entry,
            &[],
        )
        .unwrap();

        let order: Vec<&str> = source
            .entries
            .iter()
            .map(|entry| entry.display_path.as_str())
            .collect();
        assert_eq!(
            order,
            [
                "objects\\alpha.model",
                "objects\\source.model",
                "objects\\source_copy.model",
                "objects\\zulu.model",
            ]
        );
    }

    #[test]
    fn single_file_registration_updates_browser_source_and_preserves_group() {
        let old_entry = TagEntry {
            key: "file:old".to_owned(),
            display_path: "old.model".to_owned(),
            group_tag: test_tag().header.group_tag,
            group_name: Some("camera_track".into()),
            location: TagEntryLocation::LooseFile(PathBuf::from("old.model")),
        };
        let new_entry = TagEntry {
            key: "file:new".to_owned(),
            display_path: "new.model".to_owned(),
            group_tag: old_entry.group_tag,
            group_name: old_entry.group_name.clone(),
            location: TagEntryLocation::LooseFile(PathBuf::from("new.model")),
        };
        let entries = vec![old_entry];
        let mut source = LoadedSourceData {
            label: "single file".to_owned(),
            tree: crate::core::source::build_tree(&entries),
            group_tree: crate::core::source::build_group_tree(&entries),
            entries: entries.into(),
            complete_scan: false,
            ..LoadedSourceData::for_test(
                TagSource::SingleFile {
                    path: PathBuf::from("old.model"),
                },
                Vec::new(),
            )
        };

        source.upsert_entry(new_entry.clone(), &[]);

        assert_eq!(source.entries.len(), 2);
        assert!(
            source.entries.iter().any(|entry| {
                entry.key == new_entry.key && entry.group_tag == new_entry.group_tag
            })
        );
        assert!(source.all_entries.is_empty());
        assert!(source.tree.entries.contains(&1));
        assert!(
            source
                .group_tree
                .children
                .iter()
                .flat_map(|node| node.entries.iter())
                .any(|&index| source.entries[index].key == new_entry.key)
        );
    }

    /// A dot in a folder name is not the tag's extension, so a duplicate of an
    /// extensionless path keeps its folder and the dialog offers no extension.
    #[test]
    fn a_dot_in_a_folder_is_not_taken_for_the_duplicate_s_extension() {
        assert_eq!(
            duplicate_display_path("levels\\a10.old\\crate", "copy", TagNaming::Extension),
            "levels\\a10.old\\copy"
        );
        assert_eq!(
            duplicate_display_path("levels\\a10.old\\crate.biped", "copy", TagNaming::Extension),
            "levels\\a10.old\\copy.biped"
        );
        let parts = duplicate_dialog_parts("levels\\a10.old\\crate", TagNaming::Extension);
        assert_eq!(parts.fixed_parent, "levels\\a10.old");
        assert_eq!(parts.prefill, "crate_copy");
        assert_eq!(parts.extension, "");
    }

    /// The refusal for a Windows-illegal character says the name cannot hold it.
    #[test]
    fn a_windows_illegal_character_is_refused_with_cannot() {
        let error = validate_leaf_characters("cr?te", "Tag names", "Enter a new tag name")
            .unwrap_err();
        assert_eq!(error, "Tag names cannot contain a Windows-illegal character");
    }

    /// Tests against a Campaign Evolved install's containers; each skips
    /// without one.
    mod ce_paks {
        use super::*;
        use crate::core::test_kits::mount_ce_paks;

        /// Every tag the install mounts must be able to name the `.uasset` wrapper it
        /// belongs to.
        ///
        /// The Marine biped could not: swapping `.ubulk` for `.uasset` on the indexed
        /// payload path produced `objects/characters/Marine/marine-biped.uasset`, and
        /// the container spells that folder `marine`. A directory index is matched byte
        /// for byte, so the copy failed with "path not found in container" against a
        /// path nothing had ever held. This is that failure, asked of every tag at once
        /// rather than of the one that happened to be reported.
        #[test]
        fn every_container_tag_can_name_its_wrapper() {
            let Some(loaded) = mount_ce_paks() else { return };
            let TagSource::IoStoreContainerSet {
                containers,
                packages,
                ..
            } = &loaded.source
            else {
                panic!("not a container set");
            };
            let mut unresolved = Vec::new();
            let mut assembled_would_have_failed = 0usize;
            for entry in &loaded.entries {
                let TagEntryLocation::Container {
                    container,
                    rel_path,
                } = &entry.location
                else {
                    continue;
                };
                match resolve_source_uasset(containers, packages, *container, rel_path) {
                    Ok(resolved) => {
                        if resolved.how != "same container" {
                            assembled_would_have_failed += 1;
                        }
                    }
                    Err(_) if unresolved.len() < 20 => {
                        unresolved.push(format!("{} ({rel_path})", entry.display_path))
                    }
                    Err(_) => {}
                }
            }
            eprintln!(
                "{assembled_would_have_failed} of {} tags need more than an extension swap to find their \
             wrapper",
                loaded.entries.len()
            );
            assert!(
                unresolved.is_empty(),
                "{} tag(s) have no resolvable wrapper, e.g. {}",
                unresolved.len(),
                unresolved.join(", ")
            );
        }
    }
}
