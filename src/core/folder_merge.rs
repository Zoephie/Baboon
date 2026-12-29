//! Filesystem planning and rollback for recursive folder merges. Planning never
//! writes; callers supply review decisions and recovery-copy destinations.
use sha2::{Digest, Sha256};
use crate::core::group_folders::TagNaming;
use blam_tags::io::atomic::{self, Commit};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Replace,
    Skip,
    KeepBoth,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fingerprint {
    pub directory: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub readonly: bool,
    /// The file's SHA-256, for a fingerprint taken with contents; `None`
    /// for a metadata-only one, which can't say two files match.
    digest: Option<[u8; 32]>,
}

impl Fingerprint {
    /// Whether two files hold the same bytes, whenever each was written.
    /// False unless both fingerprints were taken with contents.
    pub fn same_contents(&self, other: &Fingerprint) -> bool {
        !self.directory
            && !other.directory
            && self.size == other.size
            && self.digest.is_some()
            && self.digest == other.digest
    }
}

pub(crate) fn fingerprint(path: &Path) -> Result<Fingerprint, String> {
    fingerprint_cancellable(path, &|| false)
}

pub(crate) fn fingerprint_cancellable(
    path: &Path,
    cancelled: &impl Fn() -> bool,
) -> Result<Fingerprint, String> {
    fingerprint_inner(path, true, cancelled)
}

/// Metadata is sufficient to notice ordinary edits outside the reviewed files.
/// Reviewed files and their referrers additionally receive a content digest.
pub(crate) fn metadata_fingerprint(path: &Path) -> Result<Fingerprint, String> {
    fingerprint_inner(path, false, &|| false)
}

fn fingerprint_inner(
    path: &Path,
    contents: bool,
    cancelled: &impl Fn() -> bool,
) -> Result<Fingerprint, String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("Could not inspect {}: {e}", path.display()))?;
    if meta.file_type().is_symlink() || (!meta.is_dir() && !meta.is_file()) {
        return Err(format!(
            "Links and special files cannot be merged: {}",
            path.display()
        ));
    }
    let mut digest = None;
    if contents && meta.is_file() {
        let mut hasher = Sha256::new();
        let mut file =
            fs::File::open(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
        let mut buffer = [0; 65536];
        loop {
            if cancelled() {
                return Err("Folder operation cancelled; no files changed".into());
            }
            let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            hasher.update(&buffer[..n]);
        }
        digest = Some(hasher.finalize().into());
    }
    Ok(Fingerprint {
        directory: meta.is_dir(),
        size: meta.len(),
        modified: meta.modified().ok(),
        readonly: meta.permissions().readonly(),
        digest,
    })
}

/// Preserve the original timestamps in recovery and rollback copies.
pub(crate) fn copy_backup(source: &Path, target: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(source).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(format!(
            "Recovery source is no longer a regular file: {}",
            source.display()
        ));
    }
    if fs::symlink_metadata(target).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!(
            "Cannot restore through a link: {}",
            target.display()
        ));
    }
    let mut times = fs::FileTimes::new();
    if let Ok(time) = metadata.modified() {
        times = times.set_modified(time);
    }
    if let Ok(time) = metadata.accessed() {
        times = times.set_accessed(time);
    }
    let mut input = fs::File::open(source).map_err(|e| e.to_string())?;
    atomic::replace_file(
        target,
        Commit::Rename,
        |output| -> io::Result<()> {
            io::copy(&mut input, output)?;
            output.flush()?;
            output.get_ref().set_times(times)?;
            output.get_ref().set_permissions(metadata.permissions())
        },
        |_| Ok(()),
    )
    .map_err(|e| format!("Could not preserve {}: {e}", source.display()))
}

#[derive(Clone, Debug)]
pub(crate) struct Conflict {
    pub incoming: PathBuf,
    pub existing: PathBuf,
    pub incoming_info: Fingerprint,
    pub existing_info: Fingerprint,
}
impl Conflict {
    pub fn replace_allowed(&self) -> bool {
        !self.incoming_info.directory && !self.existing_info.directory
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Inventory {
    roots: Vec<(PathBuf, PathBuf)>,
    /// How the kit names its tag files, which Keep Both follows.
    naming: TagNaming,
    pub source_items: BTreeMap<PathBuf, Fingerprint>,
    destination_items: BTreeMap<PathBuf, Fingerprint>,
    children: BTreeMap<PathBuf, Vec<PathBuf>>,
}

fn tree(
    path: &Path,
    cancelled: &impl Fn() -> bool,
) -> Result<BTreeMap<PathBuf, Fingerprint>, String> {
    tree_inner(path, true, cancelled)
}

/// [`tree`] without content digests, for walks that only need the shape of
/// the tree and each file's flags: hashing every file to read its read-only
/// bit costs a full read of the folder.
fn metadata_tree(path: &Path) -> Result<BTreeMap<PathBuf, Fingerprint>, String> {
    tree_inner(path, false, &|| false)
}

fn tree_inner(
    path: &Path,
    contents: bool,
    cancelled: &impl Fn() -> bool,
) -> Result<BTreeMap<PathBuf, Fingerprint>, String> {
    let mut items = BTreeMap::new();
    let mut names = HashSet::new();
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Ok(items);
    }
    for item in walkdir::WalkDir::new(path)
        .follow_links(false)
        .sort_by_file_name()
    {
        if cancelled() {
            return Err("Folder operation cancelled; no files changed".into());
        }
        let item = item.map_err(|e| e.to_string())?;
        if !names.insert(path_key(item.path())) {
            return Err(format!(
                "Ambiguous names differing only in case: {}",
                item.path().display()
            ));
        }
        items.insert(
            item.path().to_owned(),
            fingerprint_inner(item.path(), contents, cancelled)?,
        );
    }
    Ok(items)
}

/// Tag paths are case insensitive even on a case-sensitive host. Ambiguous
/// siblings are rejected rather than arbitrarily overwriting one of them.
pub(crate) fn matching_path(path: &Path) -> Result<Option<PathBuf>, String> {
    FolderListings::default().matching_path(path)
}

/// The file or folder under `root` that `names` lead to, one folder at a
/// time, each name matched ignoring case: [`matching_path`] matches only
/// the last, and on a case-sensitive disk every folder on the way must
/// match too (a kit's `Rasterizer` for `rasterizer`).
#[cfg(test)]
pub(crate) fn matching_path_under(root: &Path, names: &[&str]) -> Result<Option<PathBuf>, String> {
    let mut path = root.to_path_buf();
    for name in names {
        match matching_path(&path.join(name))? {
            Some(found) => path = found,
            None => return Ok(None),
        }
    }
    Ok(Some(path))
}

/// Folder listings read once and kept for one pass that does not write, so
/// [`matching_path`] questions about many siblings cost one directory read
/// per folder instead of one per question. A plan over thousands of files
/// into a folder of thousands would otherwise read millions of entries.
#[derive(Default)]
pub(crate) struct FolderListings {
    /// Each folder's entries by ASCII-lowercased name; `None` when the folder
    /// does not exist.
    folders: HashMap<PathBuf, Option<HashMap<String, Vec<PathBuf>>>>,
}

impl FolderListings {
    /// [`matching_path`], answered from the cached listing of `path`'s parent.
    pub(crate) fn matching_path(&mut self, path: &Path) -> Result<Option<PathBuf>, String> {
        let Some(parent) = path.parent() else {
            return Ok(None);
        };
        let leaf = path
            .file_name()
            .ok_or("Path has no leaf")?
            .to_string_lossy()
            .to_ascii_lowercase();
        if !self.folders.contains_key(parent) {
            let listing = Self::list(parent)?;
            self.folders.insert(parent.to_owned(), listing);
        }
        let Some(Some(listing)) = self.folders.get(parent) else {
            return Ok(None);
        };
        match listing.get(&leaf).map(Vec::as_slice) {
            None | Some([]) => Ok(None),
            Some([only]) => Ok(Some(only.clone())),
            Some(_) => Err(format!(
                "Ambiguous names differing only in case: {}",
                path.display()
            )),
        }
    }

    fn list(parent: &Path) -> Result<Option<HashMap<String, Vec<PathBuf>>>, String> {
        if !parent.exists() {
            return Ok(None);
        }
        let mut listing: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for entry in fs::read_dir(parent).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            listing
                .entry(entry.file_name().to_string_lossy().to_ascii_lowercase())
                .or_default()
                .push(entry.path());
        }
        Ok(Some(listing))
    }
}

/// How a complete rollback's message ends, so a caller can tell a rollback
/// that put every file back from one that could not, without its own copy of
/// the wording drifting away from this one.
pub(crate) const ROLLBACK_COMPLETE: &str = "Recovery copies were retained.";

impl Inventory {
    #[cfg(test)]
    pub fn scan(
        source: &Path,
        destination: &Path,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        Self::scan_many(&[(source.to_owned(), destination.to_owned())], TagNaming::Extension, cancelled)
    }
    pub fn scan_many(
        roots: &[(PathBuf, PathBuf)],
        naming: TagNaming,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        let mut source_items = BTreeMap::new();
        let mut destination_items = BTreeMap::new();
        for (source, destination) in roots {
            source_items.extend(tree(source, cancelled)?);
            destination_items.extend(tree(destination, cancelled)?);
        }
        let mut children: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        for item in source_items.keys() {
            children
                .entry(item.parent().ok_or("Invalid source path")?.to_owned())
                .or_default()
                .push(item.clone());
        }
        Ok(Self {
            roots: roots.to_vec(),
            naming,
            source_items,
            destination_items,
            children,
        })
    }
    pub fn unchanged(&self, cancelled: &impl Fn() -> bool) -> Result<bool, String> {
        let current = Self::scan_many(&self.roots, self.naming, cancelled)?;
        Ok(self.source_items == current.source_items
            && self.destination_items == current.destination_items)
    }
    pub fn files(&self) -> usize {
        self.source_items.values().filter(|i| !i.directory).count()
    }
    pub fn conflicts(&self, cancelled: &impl Fn() -> bool) -> Result<usize, String> {
        let mut count = 0;
        self.plan(
            |conflict| {
                count += 1;
                Ok(if conflict.replace_allowed() {
                    Choice::Replace
                } else {
                    Choice::Skip
                })
            },
            cancelled,
        )?;
        Ok(count)
    }
    pub fn plan(
        &self,
        mut decide: impl FnMut(Conflict) -> Result<Choice, String>,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Plan, String> {
        let mut planning = Planning {
            plan: Plan {
                files: Vec::new(),
                directories: Vec::new(),
                source_directories: Vec::new(),
                new_directories: HashSet::new(),
            },
            reserved: HashSet::new(),
            // Planning writes nothing, so one listing per folder serves it all.
            listings: FolderListings::default(),
        };
        for (source, destination) in &self.roots {
            self.plan_item(source, destination, &mut planning, &mut decide, cancelled)?;
        }
        Ok(planning.plan)
    }
    fn plan_item(
        &self,
        source: &Path,
        requested: &Path,
        planning: &mut Planning,
        decide: &mut impl FnMut(Conflict) -> Result<Choice, String>,
        cancelled: &impl Fn() -> bool,
    ) -> Result<(), String> {
        let Planning { plan, reserved, listings } = &mut *planning;
        if cancelled() {
            return Err("Folder operation cancelled; no files changed".into());
        }
        let info = self
            .source_items
            .get(source)
            .ok_or("Source changed during review")?;
        let existing = listings.matching_path(requested)?;
        let mut target = existing.clone().unwrap_or_else(|| requested.to_owned());
        let mut replace = false;
        // Reserve unsuffixed sibling names too, even if their source files have
        // not been visited yet. Keep Both must not steal an incoming filename.
        // Only these few are collected; `reserved`, which holds every item
        // planned so far, is consulted in place rather than copied.
        let also_occupied = || {
            let mut occupied: HashSet<String> = self.roots.iter().map(|(_, target)| path_key(target)).collect();
            if let Some(siblings) = source.parent().and_then(|parent| self.children.get(parent)) {
                occupied.extend(
                    siblings
                        .iter()
                        .filter_map(|p| p.file_name())
                        .map(|name| path_key(&requested.with_file_name(name))),
                );
            }
            occupied
        };
        if let Some(existing) = existing {
            // The scan already fingerprinted, with contents, every file in the
            // destination trees; only a match outside them needs reading.
            let other = match self.destination_items.get(&existing) {
                Some(info) => info.clone(),
                None => fingerprint(&existing)?,
            };
            if !info.directory || !other.directory {
                let conflict = Conflict {
                    incoming: source.to_owned(),
                    existing,
                    incoming_info: info.clone(),
                    existing_info: other,
                };
                match decide(conflict.clone())? {
                    Choice::Skip => return Ok(()),
                    Choice::Replace if conflict.replace_allowed() => replace = true,
                    Choice::Replace => {
                        return Err("A file/folder mismatch cannot be replaced".into());
                    }
                    Choice::KeepBoth => {
                        let also = also_occupied();
                        let taken = |key: &str| reserved.contains(key) || also.contains(key);
                        target = unused_name_in(requested, info.directory, self.naming, &taken, listings)?
                    }
                }
            }
        } else if reserved.contains(&path_key(&target)) {
            let also = also_occupied();
            let taken = |key: &str| reserved.contains(key) || also.contains(key);
            target = unused_name_in(&target, info.directory, self.naming, &taken, listings)?;
        }
        reserved.insert(path_key(&target));
        if info.directory {
            if !target.exists() {
                plan.new_directories.insert(target.clone());
            }
            plan.directories.push(target.clone());
            plan.source_directories.push(source.to_owned());
            if let Some(children) = self.children.get(source) {
                for child in children {
                    self.plan_item(
                        child,
                        &target.join(child.file_name().unwrap()),
                        planning,
                        decide,
                        cancelled,
                    )?;
                }
            }
        } else {
            plan.files.push(PlannedFile {
                source: source.to_owned(),
                target,
                replace,
            });
        }
        Ok(())
    }
}

/// A plan as it is built: what it holds so far, every target name it has
/// reserved, and the destination listings read along the way.
struct Planning {
    plan: Plan,
    reserved: HashSet<String>,
    listings: FolderListings,
}

use crate::core::tag_key::path_identity as path_key;

pub(crate) fn snapshot(
    roots: &[PathBuf],
    cancelled: &impl Fn() -> bool,
) -> Result<BTreeMap<PathBuf, Fingerprint>, String> {
    let mut result = BTreeMap::new();
    for root in roots {
        result.extend(tree(root, cancelled)?);
    }
    Ok(result)
}
pub(crate) fn unused_name(
    path: &Path,
    directory: bool,
    naming: TagNaming,
    reserved: &HashSet<String>,
) -> Result<PathBuf, String> {
    unused_name_in(path, directory, naming, &|key| reserved.contains(key), &mut FolderListings::default())
}

/// [`unused_name`], probing candidates through `listings`.
fn unused_name_in(
    path: &Path,
    directory: bool,
    naming: TagNaming,
    taken: &dyn Fn(&str) -> bool,
    listings: &mut FolderListings,
) -> Result<PathBuf, String> {
    let leaf = path.file_name().ok_or("Path has no leaf")?;
    let (stem, extension) = if directory || naming == TagNaming::GroupFolder {
        (leaf, None)
    } else {
        (path.file_stem().unwrap_or(leaf), path.extension())
    };
    for n in 1..u32::MAX {
        let mut name = stem.to_os_string();
        name.push(format!(" ({n})"));
        if let Some(ext) = extension {
            name.push(".");
            name.push(ext);
        }
        let candidate = path.with_file_name(name);
        if !taken(&path_key(&candidate)) && listings.matching_path(&candidate)?.is_none() {
            return Ok(candidate);
        }
    }
    Err("No unused Keep Both name is available".into())
}

#[derive(Clone, Debug)]
pub(crate) struct PlannedFile {
    pub source: PathBuf,
    pub target: PathBuf,
    pub replace: bool,
}
#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub files: Vec<PlannedFile>,
    pub directories: Vec<PathBuf>,
    source_directories: Vec<PathBuf>,
    new_directories: HashSet<PathBuf>,
}
impl Plan {
    /// A plan that copies just these files, creating the folders they need.
    pub fn of_files(files: Vec<PlannedFile>) -> Self {
        Self {
            files,
            directories: Vec::new(),
            source_directories: Vec::new(),
            new_directories: HashSet::new(),
        }
    }
    pub fn target_folder(&self, source: &Path) -> Option<&Path> {
        self.source_directories
            .iter()
            .position(|path| path == source)
            .map(|index| self.directories[index].as_path())
    }
    pub fn vacant_targets(&self) -> Result<bool, String> {
        // Read fresh from disk, but each folder only once for this check.
        let mut listings = FolderListings::default();
        for path in self
            .new_directories
            .iter()
            .chain(self.files.iter().filter(|f| !f.replace).map(|f| &f.target))
        {
            if listings.matching_path(path)?.is_some() {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// The folder rollback journals go in, beside a kit's `tags` folder: on the
/// same drive, so a moved or deleted original is renamed into it rather than
/// copied, and out of reach of the system's temporary-file cleanup in case a
/// rollback fails and its copies are all that is left.
pub(crate) const JOURNAL_FOLDER: &str = ".baboon-journal";

/// A disk-backed rollback journal, also covering reference rewrites outside the
/// merged folder. Dropping an unfinished transaction attempts rollback.
pub(crate) struct Transaction {
    directory: PathBuf,
    originals: BTreeMap<PathBuf, Option<PathBuf>>,
    created_directories: Vec<PathBuf>,
    removed_directories: Vec<PathBuf>,
    owned_files: HashSet<PathBuf>,
    changed: HashSet<PathBuf>,
    finished: bool,
}
impl Transaction {
    /// Preserve every original before deleting any member of a batch.
    pub fn delete_items(
        &mut self,
        roots: &[PathBuf],
        mut preserve: impl FnMut(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        // Deleting needs each item's kind and read-only bit, not its digest.
        let mut items = BTreeMap::new();
        for root in roots {
            items.extend(metadata_tree(root)?);
        }
        // Read-only files refuse before anything changes.
        for (path, info) in &items {
            if !info.directory && info.readonly {
                return Err(format!("File is read-only: {}", path.display()));
            }
        }
        for (path, info) in &items {
            if !info.directory {
                preserve(path)?;
            }
        }
        // Deleting moves each original into the journal: no second copy.
        for (path, info) in &items {
            if !info.directory {
                self.take(path)?;
            }
        }
        let mut dirs: Vec<_> = items
            .into_iter()
            .filter(|(_, info)| info.directory)
            .map(|(path, _)| path)
            .collect();
        dirs.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
        for path in dirs {
            fs::remove_dir(&path).map_err(|e| e.to_string())?;
            self.removed_directories.push(path);
        }
        Ok(())
    }
    /// A journal in the system's temporary folder, for tests and callers with
    /// no kit.
    pub fn new() -> Result<Self, String> {
        Self::at(std::env::temp_dir().join(format!("baboon-merge-{}", uuid::Uuid::new_v4())))
    }
    /// A journal beside `tags_root` (see [`JOURNAL_FOLDER`]), or in the
    /// temporary folder when that can't be created.
    pub fn for_kit(tags_root: &Path) -> Result<Self, String> {
        let Some(kit) = tags_root.parent() else {
            return Self::new();
        };
        let folder = kit.join(JOURNAL_FOLDER);
        // Another job that ends takes the empty shared folder away, perhaps just
        // before ours is made in it: make it again. The error of that moment
        // has another kind on each system, so any one is tried again.
        let mut refused = None;
        for _ in 0..64 {
            if fs::create_dir_all(&folder).is_ok() {
                match Self::at(folder.join(uuid::Uuid::new_v4().to_string())) {
                    Ok(made) => return Ok(made),
                    Err(e) => refused = Some(e),
                }
            }
            std::thread::yield_now();
        }
        refused.map_or_else(Self::new, Err)
    }
    fn at(directory: PathBuf) -> Result<Self, String> {
        fs::create_dir(&directory).map_err(|e| {
            format!(
                "Could not create the rollback folder {}: {e}",
                directory.display()
            )
        })?;
        Ok(Self {
            directory,
            originals: BTreeMap::new(),
            created_directories: Vec::new(),
            removed_directories: Vec::new(),
            owned_files: HashSet::new(),
            changed: HashSet::new(),
            finished: false,
        })
    }
    pub fn remember(&mut self, path: &Path) -> Result<(), String> {
        if self.originals.contains_key(path) {
            return Ok(());
        }
        let original = if path.try_exists().map_err(|e| e.to_string())? {
            if metadata_fingerprint(path)?.readonly {
                return Err(format!("File is read-only: {}", path.display()));
            }
            let backup = self.directory.join(self.originals.len().to_string());
            copy_backup(path, &backup).map_err(|e| {
                format!(
                    "Could not prepare rollback copy for {}: {e}",
                    path.display()
                )
            })?;
            Some(backup)
        } else {
            None
        };
        self.originals.insert(path.to_owned(), original);
        Ok(())
    }
    /// Remove `path`, keeping it in the journal for rollback: renamed there
    /// (free on the same drive), or copied and deleted when that fails.
    fn take(&mut self, path: &Path) -> Result<(), String> {
        if !self.originals.contains_key(path) {
            if metadata_fingerprint(path)?.readonly {
                return Err(format!("File is read-only: {}", path.display()));
            }
            let backup = self.directory.join(self.originals.len().to_string());
            if fs::rename(path, &backup).is_ok() {
                self.originals.insert(path.to_owned(), Some(backup));
                self.changed.insert(path.to_owned());
                return Ok(());
            }
            self.remember(path)?;
        }
        self.changed.insert(path.to_owned());
        fs::remove_file(path).map_err(|e| format!("Could not remove {}: {e}", path.display()))
    }
    /// Mark an external atomic reference write, after preserving its original.
    pub fn will_modify(&mut self, path: &Path) -> Result<(), String> {
        self.remember(path)?;
        self.changed.insert(path.to_owned());
        Ok(())
    }
    fn directory(&mut self, path: &Path) -> Result<(), String> {
        if path.is_dir() {
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            self.directory(parent)?;
        }
        fs::create_dir(path).map_err(|e| format!("Could not create {}: {e}", path.display()))?;
        self.created_directories.push(path.to_owned());
        Ok(())
    }
    pub fn apply(
        &mut self,
        plan: &Plan,
        preserve: impl FnMut(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        self.apply_cancellable(plan, preserve, &|| false)
    }
    /// [`Self::apply`], stopping between files once `cancelled` says so.
    /// What was written stays journalled, so rolling back undoes it.
    pub fn apply_cancellable(
        &mut self,
        plan: &Plan,
        mut preserve: impl FnMut(&Path) -> Result<(), String>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        if !plan.vacant_targets()? {
            return Err("Destination changed after review; start the operation again".into());
        }
        // All recovery and rollback copies must succeed before any file changes.
        for item in &plan.files {
            self.remember(&item.target)?;
            if item.replace {
                preserve(&item.target)?;
            }
        }
        for directory in &plan.directories {
            self.directory(directory)?;
        }
        for item in &plan.files {
            if cancelled() {
                return Err("Cancelled".into());
            }
            if let Some(parent) = item.target.parent() {
                self.directory(parent)?;
            }
            let mut input = fs::File::open(&item.source).map_err(|e| e.to_string())?;
            let modified = input.metadata().and_then(|m| m.modified()).ok();
            let copy = |output: &mut BufWriter<fs::File>| -> io::Result<()> {
                io::copy(&mut input, output)?;
                output.flush()?;
                if let Some(modified) = modified {
                    output.get_ref().set_times(fs::FileTimes::new().set_modified(modified))?;
                }
                Ok(())
            };
            if item.replace {
                atomic::replace_file(&item.target, Commit::Rename, copy, |_| Ok(()))
                    .map_err(|e| format!("Could not replace {}: {e}", item.target.display()))?;
                self.owned_files.insert(item.target.clone());
                self.changed.insert(item.target.clone());
            } else {
                let output = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&item.target)
                    .map_err(|e| format!("Could not create {}: {e}", item.target.display()))?;
                self.owned_files.insert(item.target.clone());
                self.changed.insert(item.target.clone());
                let mut copy = copy;
                copy(&mut BufWriter::new(output)).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
    pub fn remove_sources(&mut self, plan: &Plan) -> Result<(), String> {
        for item in &plan.files {
            if metadata_fingerprint(&item.source)?.readonly {
                return Err(format!("File is read-only: {}", item.source.display()));
            }
        }
        // Each moved original goes into the journal rather than being copied
        // there and deleted.
        for item in &plan.files {
            self.take(&item.source)?;
        }
        let mut directories = plan.source_directories.clone();
        directories.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
        for directory in directories {
            if fs::read_dir(&directory)
                .map_err(|e| e.to_string())?
                .next()
                .is_none()
            {
                fs::remove_dir(&directory).map_err(|e| e.to_string())?;
                self.removed_directories.push(directory);
            }
        }
        Ok(())
    }
    pub fn rollback(&mut self, error: &str) -> String {
        let failed = self.restore();
        if failed.is_empty() {
            self.remove_directory();
            format!("{error}; changes rolled back. {ROLLBACK_COMPLETE}")
        } else {
            format!(
                "{error}; could not restore: {}. Rollback copies retained at {}",
                failed.join("; "),
                self.directory.display()
            )
        }
    }
    /// Put every changed path back as it was: originals restored, files the
    /// operation created removed, its new folders taken away and removed
    /// ones made again. Returns what couldn't be put back; the journal is
    /// left for the caller to remove.
    fn restore(&mut self) -> Vec<String> {
        let mut failed = Vec::new();
        for directory in self.removed_directories.iter().rev() {
            if let Err(e) = fs::create_dir_all(directory) {
                failed.push(format!("{}: {e}", directory.display()));
            }
        }
        for (path, backup) in &self.originals {
            if !self.changed.contains(path) {
                continue;
            }
            let result = if let Some(backup) = backup {
                path.parent()
                    .map(fs::create_dir_all)
                    .transpose()
                    .map_err(|e| e.to_string())
                    .and_then(|_| {
                        // Renamed back when it can be. A link at `path` is
                        // never written through: copy_backup refuses it.
                        let link =
                            fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
                        if !link && fs::rename(backup, path).is_ok() {
                            Ok(())
                        } else {
                            copy_backup(backup, path)
                        }
                    })
            } else if self.owned_files.contains(path) && path.exists() {
                fs::remove_file(path).map_err(|e| e.to_string())
            } else {
                Ok(())
            };
            if let Err(e) = result {
                failed.push(format!("{}: {e}", path.display()));
            }
        }
        for directory in self.created_directories.iter().rev() {
            // A folder that has gained something since (a tag saved into it
            // after an import, say) is left with it: that isn't ours to take.
            let occupied = fs::read_dir(directory).is_ok_and(|mut entries| entries.next().is_some());
            if directory.exists()
                && !occupied
                && let Err(e) = fs::remove_dir(directory)
            {
                failed.push(format!("{}: {e}", directory.display()));
            }
        }
        self.finished = true;
        failed
    }
    pub fn commit(mut self) {
        self.finished = true;
        self.remove_directory();
    }
    /// Finish, keeping the journal so the whole operation can be undone in
    /// one step later: see [`Undoable`].
    pub fn commit_undoable(mut self) -> Undoable {
        self.finished = true;
        let mut after: Vec<_> = self
            .changed
            .iter()
            .map(|path| (path.clone(), fingerprint(path).ok()))
            .collect();
        after.sort_by(|a, b| a.0.cmp(&b.0));
        Undoable {
            transaction: self,
            after,
            keep_journal: false,
        }
    }
    /// Remove this journal, and the kit's journal folder once it is empty.
    fn remove_directory(&self) {
        let _ = fs::remove_dir_all(&self.directory);
        if let Some(parent) = self.directory.parent()
            && parent
                .file_name()
                .is_some_and(|name| name == JOURNAL_FOLDER)
        {
            let _ = fs::remove_dir(parent);
        }
    }
}
/// A finished operation that can still be undone in one step. Its journal
/// stays beside the kit, holding the original of everything it replaced or
/// rewrote, until it is undone or dropped; dropping it (another file
/// operation started, or Baboon closed) just removes the journal.
pub(crate) struct Undoable {
    transaction: Transaction,
    /// Every path the operation changed, as it left it: `None` where it
    /// left nothing.
    after: Vec<(PathBuf, Option<Fingerprint>)>,
    /// Set when undoing failed part way: the journal's copies are all that
    /// is left of what couldn't be put back.
    keep_journal: bool,
}

impl Undoable {
    /// Every path the operation changed.
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.after.iter().map(|(path, _)| path.as_path())
    }

    /// The first path that has changed since the operation finished, if one
    /// has: undoing would throw that change away.
    pub fn changed_since(&self) -> Option<&Path> {
        self.after
            .iter()
            .find(|(path, then)| {
                let now = fingerprint(path).ok();
                match (then, &now) {
                    (Some(then), Some(now)) => !then.same_contents(now),
                    (None, None) => false,
                    _ => true,
                }
            })
            .map(|(path, _)| path.as_path())
    }

    /// A follow-up to the operation is about to rewrite `path`: keep its
    /// original, so undoing puts it back too. Call [`Self::settle`] once the
    /// follow-up is done.
    pub fn will_modify(&mut self, path: &Path) -> Result<(), String> {
        self.transaction.will_modify(path)
    }

    /// Take every path as the operation and its follow-ups have now left
    /// it, so undoing doesn't take the follow-up's changes for later edits.
    pub fn settle(&mut self) {
        let mut after: Vec<_> = self
            .transaction
            .changed
            .iter()
            .map(|path| (path.clone(), fingerprint(path).ok()))
            .collect();
        after.sort_by(|a, b| a.0.cmp(&b.0));
        self.after = after;
    }

    /// Put everything back as it was before the operation. Refused, handing
    /// itself back, when a path has changed since; a failure part way says
    /// what couldn't be put back and where the copies are kept.
    pub fn undo(mut self) -> Result<(), (String, Option<Box<Self>>)> {
        if let Some(path) = self.changed_since() {
            let message = format!("{} has changed since", path.display());
            return Err((message, Some(Box::new(self))));
        }
        let failed = self.transaction.restore();
        if failed.is_empty() {
            return Ok(());
        }
        self.keep_journal = true;
        Err((
            format!(
                "Could not put back {}. Copies are kept at {}",
                failed.join("; "),
                self.transaction.directory.display()
            ),
            None,
        ))
    }
}

impl Drop for Undoable {
    fn drop(&mut self) {
        if !self.keep_journal {
            self.transaction.remove_directory();
        }
    }
}

impl Drop for Transaction {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.rollback("Folder operation interrupted");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_only_fingerprints_never_claim_the_same_contents() {
        let dir = crate::core::test_kits::unique_temp_dir("merge-fingerprint");
        let (a, b) = (dir.join("a"), dir.join("b"));
        fs::write(&a, b"one").unwrap();
        fs::write(&b, b"two").unwrap();
        let (meta_a, meta_b) = (metadata_fingerprint(&a).unwrap(), metadata_fingerprint(&b).unwrap());
        assert!(!meta_a.same_contents(&meta_b), "equal sizes alone say nothing");
        assert!(!fingerprint(&a).unwrap().same_contents(&fingerprint(&b).unwrap()));
        assert!(fingerprint(&a).unwrap().same_contents(&fingerprint(&a).unwrap()));
        let _ = fs::remove_dir_all(&dir);
    }

    /// Every folder on the way is matched ignoring case, not only the
    /// last name: a kit's `Maps\Fonts` for `maps/fonts`.
    #[test]
    fn a_path_under_a_root_matches_each_folder_ignoring_case() {
        let dir = crate::core::test_kits::unique_temp_dir("merge-under");
        fs::create_dir_all(dir.join("Maps").join("Fonts")).unwrap();
        fs::write(dir.join("Maps").join("Fonts").join("Font_Package.bin"), b"x").unwrap();
        let found = matching_path_under(&dir, &["maps", "fonts", "font_package.bin"]).unwrap();
        assert_eq!(found, Some(dir.join("Maps").join("Fonts").join("Font_Package.bin")));
        assert_eq!(matching_path_under(&dir, &["maps", "missing", "font_package.bin"]).unwrap(), None);
        let _ = fs::remove_dir_all(&dir);
    }

    /// The last job to end removes the shared journal folder; one that starts
    /// at that moment still gets a folder of its own beside the kit.
    #[test]
    fn a_job_that_starts_while_another_ends_gets_its_journal() {
        let kit = crate::core::test_kits::unique_temp_dir("merge-journal");
        let tags = kit.join("tags");
        fs::create_dir_all(&tags).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..500 {
                        Transaction::for_kit(&tags).unwrap().commit();
                    }
                });
            }
        });
        assert!(!kit.join(JOURNAL_FOLDER).exists(), "the last one takes the shared folder away");
        let _ = fs::remove_dir_all(&kit);
    }

    struct Tree(PathBuf);
    impl Tree {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("baboon-merge-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(root.join("source")).unwrap();
            fs::create_dir_all(root.join("target")).unwrap();
            Self(root)
        }
        fn write(&self, path: &str, bytes: &[u8]) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        fn scan(&self) -> Inventory {
            Inventory::scan(&self.0.join("source"), &self.0.join("target"), &|| false).unwrap()
        }
    }
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn failed_multi_delete_preservation_rolls_back_every_member() {
        let tree = Tree::new();
        tree.write("source/a", b"a");
        tree.write("target/b", b"b");
        let mut journal = Transaction::new().unwrap();
        let mut preserved = 0;
        let result = journal.delete_items(&[tree.0.join("source"), tree.0.join("target")], |_| {
            preserved += 1;
            if preserved == 2 {
                Err("recovery unavailable".into())
            } else {
                Ok(())
            }
        });
        assert!(result.is_err());
        journal.rollback("failed");
        assert_eq!(fs::read(tree.0.join("source/a")).unwrap(), b"a");
        assert_eq!(fs::read(tree.0.join("target/b")).unwrap(), b"b");
    }

    /// A step after the delete fails (the browser refresh, say): every file
    /// and folder already gone comes back, contents and times intact.
    #[test]
    fn a_delete_rolled_back_after_its_files_are_gone_restores_every_member() {
        let tree = Tree::new();
        tree.write("source/a", b"a");
        tree.write("source/sub/b", b"b");
        fs::create_dir_all(tree.0.join("source/empty")).unwrap();
        let modified = fs::metadata(tree.0.join("source/sub/b"))
            .unwrap()
            .modified()
            .unwrap();
        let mut journal = Transaction::for_kit(&tree.0.join("tags")).unwrap();
        journal
            .delete_items(&[tree.0.join("source")], |_| Ok(()))
            .unwrap();
        assert!(
            !tree.0.join("source").exists(),
            "deleted before the failure"
        );
        assert!(
            tree.0.join(JOURNAL_FOLDER).is_dir(),
            "the journal sits beside the tags folder"
        );
        let message = journal.rollback("the refresh failed");
        assert!(message.contains("rolled back"), "{message}");
        assert_eq!(fs::read(tree.0.join("source/a")).unwrap(), b"a");
        assert_eq!(fs::read(tree.0.join("source/sub/b")).unwrap(), b"b");
        assert_eq!(
            fs::metadata(tree.0.join("source/sub/b"))
                .unwrap()
                .modified()
                .unwrap(),
            modified
        );
        assert!(tree.0.join("source/empty").is_dir());
        assert!(
            !tree.0.join(JOURNAL_FOLDER).exists(),
            "an emptied journal folder is removed"
        );
    }

    /// A file locked partway through a delete stops it there: the files
    /// already removed come back.
    #[cfg(windows)]
    #[test]
    fn a_file_locked_partway_through_a_delete_restores_the_ones_already_removed() {
        use std::os::windows::fs::OpenOptionsExt;
        let tree = Tree::new();
        for name in ["a", "b", "c"] {
            tree.write(&format!("source/{name}"), name.as_bytes());
        }
        // Shared for reading only (FILE_SHARE_READ): it can be checked and
        // preserved, but not renamed or deleted while open.
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(tree.0.join("source/b"))
            .unwrap();
        let mut journal = Transaction::for_kit(&tree.0.join("tags")).unwrap();
        let mut preserved = Vec::new();
        let result = journal.delete_items(&[tree.0.join("source")], |path| {
            preserved.push(path.to_owned());
            Ok(())
        });
        assert!(result.is_err(), "the locked file stops the delete");
        assert!(
            !tree.0.join("source/a").exists(),
            "`a` went before `b` failed"
        );
        drop(lock);
        journal.rollback("locked");
        for name in ["a", "b", "c"] {
            assert_eq!(
                fs::read(tree.0.join(format!("source/{name}"))).unwrap(),
                name.as_bytes(),
                "{name}"
            );
        }
    }

    #[test]
    fn recursive_merge_preserves_unrelated_files_and_empty_directories() {
        let tree = Tree::new();
        tree.write("source/sub/new.bin", b"new");
        tree.write("target/sub/existing.bin", b"old");
        fs::create_dir_all(tree.0.join("source/empty")).unwrap();
        let plan = tree
            .scan()
            .plan(|_| panic!("no conflicts"), &|| false)
            .unwrap();
        let mut transaction = Transaction::new().unwrap();
        transaction
            .apply(&plan, |_| panic!("nothing overwritten"))
            .unwrap();
        transaction.remove_sources(&plan).unwrap();
        transaction.commit();
        assert_eq!(fs::read(tree.0.join("target/sub/new.bin")).unwrap(), b"new");
        assert_eq!(
            fs::read(tree.0.join("target/sub/existing.bin")).unwrap(),
            b"old"
        );
        assert!(tree.0.join("target/empty").is_dir());
        assert!(!tree.0.join("source").exists());
    }
    #[test]
    fn keep_both_reserves_suffixes_and_skip_leaves_source_files() {
        let tree = Tree::new();
        for name in ["rifle.weapon", "rifle (1).weapon", "readme"] {
            tree.write(&format!("source/{name}"), b"incoming");
            tree.write(&format!("target/{name}"), b"existing");
        }
        let plan = tree
            .scan()
            .plan(
                |c| {
                    Ok(if c.incoming.file_name().unwrap() == "readme" {
                        Choice::Skip
                    } else {
                        Choice::KeepBoth
                    })
                },
                &|| false,
            )
            .unwrap();
        assert!(
            plan.files
                .iter()
                .any(|f| f.target.ends_with("rifle (2).weapon"))
        );
        let mut transaction = Transaction::new().unwrap();
        transaction
            .apply(&plan, |_| panic!("no replacements"))
            .unwrap();
        transaction.remove_sources(&plan).unwrap();
        transaction.commit();
        assert_eq!(
            fs::read(tree.0.join("target/rifle.weapon")).unwrap(),
            b"existing"
        );
        assert_eq!(fs::read(tree.0.join("source/readme")).unwrap(), b"incoming");
    }
    #[test]
    fn mismatches_cannot_replace_directories_and_keep_both_keeps_their_contents() {
        let tree = Tree::new();
        tree.write("source/item", b"file");
        tree.write("target/item/child", b"keep");
        assert!(
            tree.scan()
                .plan(
                    |c| {
                        assert!(!c.replace_allowed());
                        Ok(Choice::Replace)
                    },
                    &|| false
                )
                .is_err()
        );
        let plan = tree
            .scan()
            .plan(|_| Ok(Choice::KeepBoth), &|| false)
            .unwrap();
        assert!(plan.files[0].target.ends_with("item (1)"));
        let mut transaction = Transaction::new().unwrap();
        transaction.apply(&plan, |_| unreachable!()).unwrap();
        transaction.commit();
        assert_eq!(fs::read(tree.0.join("target/item/child")).unwrap(), b"keep");
    }
    #[test]
    fn changed_files_and_new_items_invalidate_review_and_cancel_does_not_write() {
        let tree = Tree::new();
        tree.write("source/a", b"one");
        let inventory = tree.scan();
        tree.write("source/a", b"two");
        assert!(!inventory.unchanged(&|| false).unwrap());
        let inventory = tree.scan();
        tree.write("target/added", b"new");
        assert!(!inventory.unchanged(&|| false).unwrap());
        assert!(tree.scan().plan(|_| unreachable!(), &|| true).is_err());
        assert!(!tree.0.join("target/a").exists());
    }
    #[test]
    fn failed_recovery_copy_leaves_both_trees_untouched() {
        let tree = Tree::new();
        tree.write("source/a", b"incoming");
        tree.write("target/a", b"existing");
        let original_time = fs::metadata(tree.0.join("target/a"))
            .unwrap()
            .modified()
            .unwrap();
        let plan = tree
            .scan()
            .plan(|_| Ok(Choice::Replace), &|| false)
            .unwrap();
        let mut transaction = Transaction::new().unwrap();
        assert!(
            transaction
                .apply(&plan, |_| Err("recovery disk unavailable".into()))
                .is_err()
        );
        transaction.rollback("failed");
        assert_eq!(
            fs::metadata(tree.0.join("target/a"))
                .unwrap()
                .modified()
                .unwrap(),
            original_time
        );
        assert_eq!(fs::read(tree.0.join("source/a")).unwrap(), b"incoming");
        assert_eq!(fs::read(tree.0.join("target/a")).unwrap(), b"existing");
    }
    #[test]
    fn a_failed_replacement_leaves_the_existing_file_in_place_before_rollback() {
        let tree = Tree::new();
        tree.write("source/a", b"incoming");
        tree.write("target/a", b"existing");
        let plan = tree.scan().plan(|_| Ok(Choice::Replace), &|| false).unwrap();
        let mut transaction = Transaction::new().unwrap();
        let result = transaction.apply(&plan, |_| {
            fs::remove_file(tree.0.join("source/a")).unwrap();
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(fs::read(tree.0.join("target/a")).unwrap(), b"existing");
        transaction.rollback("failed");
    }

    #[test]
    fn rollback_restores_replacements_referrers_and_removed_empty_folders() {
        let tree = Tree::new();
        tree.write("source/a", b"incoming");
        tree.write("target/a", b"existing");
        tree.write("referrer", b"old reference");
        let original_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        fs::OpenOptions::new()
            .write(true)
            .open(tree.0.join("referrer"))
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(original_time))
            .unwrap();
        fs::create_dir_all(tree.0.join("source/empty")).unwrap();
        let plan = tree
            .scan()
            .plan(|_| Ok(Choice::Replace), &|| false)
            .unwrap();
        let mut transaction = Transaction::new().unwrap();
        transaction.will_modify(&tree.0.join("referrer")).unwrap();
        transaction.apply(&plan, |_| Ok(())).unwrap();
        transaction.remove_sources(&plan).unwrap();
        tree.write("referrer", b"new reference");
        let result = transaction.rollback("reference rewrite failed");
        assert!(result.contains("changes rolled back"));
        assert_eq!(fs::read(tree.0.join("source/a")).unwrap(), b"incoming");
        assert_eq!(fs::read(tree.0.join("target/a")).unwrap(), b"existing");
        assert_eq!(fs::read(tree.0.join("referrer")).unwrap(), b"old reference");
        assert_eq!(
            fs::metadata(tree.0.join("referrer"))
                .unwrap()
                .modified()
                .unwrap(),
            original_time
        );
        assert!(tree.0.join("source/empty").is_dir());
        assert!(!tree.0.join("target/empty").exists());
    }
    #[test]
    fn an_undoable_operation_puts_everything_back_and_refuses_after_an_edit() {
        let tree = Tree::new();
        tree.write("source/a", b"incoming a");
        tree.write("source/b", b"incoming b");
        tree.write("target/a", b"existing");
        let plan = tree
            .scan()
            .plan(|_| Ok(Choice::Replace), &|| false)
            .unwrap();
        let mut transaction = Transaction::new().unwrap();
        transaction.apply(&plan, |_| Ok(())).unwrap();
        let undoable = transaction.commit_undoable();
        assert_eq!(fs::read(tree.0.join("target/a")).unwrap(), b"incoming a");
        assert!(undoable.paths().any(|path| path.ends_with("b")));

        // An edit since: refused, and handed back to try again.
        tree.write("target/b", b"edited since");
        let (error, back) = undoable.undo().unwrap_err();
        assert!(error.contains("has changed since"), "{error}");
        let undoable = *back.expect("handed back");
        assert_eq!(fs::read(tree.0.join("target/a")).unwrap(), b"incoming a");

        tree.write("target/b", b"incoming b");
        // Back as it was left, the same bytes: now it undoes.
        let journal = undoable.transaction.directory.clone();
        undoable.undo().map_err(|(error, _)| error).unwrap();
        assert_eq!(fs::read(tree.0.join("target/a")).unwrap(), b"existing");
        assert!(!tree.0.join("target/b").exists());
        assert!(!journal.exists(), "the journal goes once undone");
    }

    /// A file saved since into a folder the operation created keeps its
    /// folder: undoing takes the rest back and doesn't fail on it.
    #[test]
    fn undoing_leaves_a_created_folder_that_has_gained_a_file() {
        let tree = Tree::new();
        tree.write("source/new/deeper/a", b"incoming a");
        tree.write("target/kept", b"existing");
        let plan = tree
            .scan()
            .plan(|_| Ok(Choice::Replace), &|| false)
            .unwrap();
        let mut transaction = Transaction::new().unwrap();
        transaction.apply(&plan, |_| Ok(())).unwrap();
        let undoable = transaction.commit_undoable();
        assert!(tree.0.join("target/new/deeper/a").is_file());

        tree.write("target/new/saved since", b"the user's");
        let journal = undoable.transaction.directory.clone();
        undoable.undo().map_err(|(error, _)| error).unwrap();
        assert!(!tree.0.join("target/new/deeper").exists(), "an emptied folder still goes");
        assert_eq!(fs::read(tree.0.join("target/new/saved since")).unwrap(), b"the user's");
        assert!(!journal.exists(), "the journal goes once undone");
    }

    /// A delete still refuses a read-only file before anything moves, though
    /// it no longer hashes the files to learn that.
    #[test]
    fn a_delete_refuses_a_read_only_file_without_moving_anything() {
        let tree = Tree::new();
        tree.write("source/a", b"a");
        tree.write("source/b", b"b");
        let path = tree.0.join("source/b");
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions.clone()).unwrap();
        let mut journal = Transaction::new().unwrap();
        let result = journal.delete_items(&[tree.0.join("source")], |_| Ok(()));
        assert!(result.unwrap_err().contains("read-only"));
        assert!(tree.0.join("source/a").is_file(), "nothing was taken");
        journal.commit();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&path, permissions).unwrap();
    }

    /// The scan's fingerprint of a destination file is what a conflict
    /// reports, rather than a second read of the file during planning. A
    /// change after the scan is caught by `unchanged` before anything is
    /// written, not by the plan.
    #[test]
    fn a_conflict_reports_the_destination_fingerprint_the_scan_took() {
        let tree = Tree::new();
        tree.write("source/a", b"new");
        tree.write("target/a", b"old");
        let inventory = tree.scan();
        tree.write("target/a", b"changed after the scan");
        let mut seen = None;
        inventory
            .plan(
                |conflict| {
                    seen = Some(conflict.existing_info.size);
                    Ok(Choice::Skip)
                },
                &|| false,
            )
            .unwrap();
        assert_eq!(seen, Some(3));
        assert!(!inventory.unchanged(&|| false).unwrap());
    }

    /// One listing per folder answers every question in a pass, case
    /// insensitively, and still refuses names differing only in case.
    #[test]
    fn folder_listings_answer_from_one_read_of_each_folder() {
        let tree = Tree::new();
        tree.write("target/Alpha.txt", b"a");
        let mut listings = FolderListings::default();
        assert_eq!(
            listings.matching_path(&tree.0.join("target/alpha.TXT")).unwrap(),
            Some(tree.0.join("target/Alpha.txt"))
        );
        // Written after the folder was listed: the pass keeps its listing.
        tree.write("target/beta.txt", b"b");
        assert_eq!(listings.matching_path(&tree.0.join("target/beta.txt")).unwrap(), None);
        assert!(matching_path(&tree.0.join("target/BETA.txt")).unwrap().is_some());
        assert_eq!(listings.matching_path(&tree.0.join("missing/x")).unwrap(), None);
        tree.write("target/gamma", b"g");
        if fs::write(tree.0.join("target/GAMMA"), b"G").is_ok()
            && fs::read_dir(tree.0.join("target")).unwrap().count() == 4
        {
            // A case-sensitive host: two names for one tag path.
            assert!(FolderListings::default().matching_path(&tree.0.join("target/gamma")).is_err());
        }
    }
}
