//! Tag-source discovery, loading, indexing, and browser-tree construction.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result, anyhow};
use blam_tags::tag_files::tag_files_dx9::{ClassicHeader, read_classic_tag_file};
use blam_tags::iostore::{IoStoreArchive, parse_ublock_stem};
use blam_tags::monolithic::MonolithicCache;
use blam_tags::paths::group_tag_to_extension;
use blam_tags::{TagFile, TagLayout, format_group_tag};
use rusqlite::{Connection, OptionalExtension, params};
use walkdir::WalkDir;

use crate::core::format::TagNameIndex;
use crate::core::game::GameId;
use crate::core::tag_key::file_key_path;
use crate::core::tag_path;

#[derive(Clone, Copy, Debug, Default)]
/// Snapshot reported while a background loose-folder index scan is running.
/// Counts are advisory UI progress and never define the resulting entry set.
pub struct EntryIndexScanProgress {
    pub processed: usize,
    pub total: usize,
    pub matched: usize,
}

#[derive(Clone)]
/// A stable browser entry identifying one tag within a [`TagSource`].
///
/// `key` is the application identity used by tabs and caches; `display_path`
/// is user-facing and is not necessarily an absolute filesystem path.
/// Callers must preserve `key` across tree rebuilds so open documents remain
/// associated with the same on-disk or monolithic tag.
pub struct TagEntry {
    pub key: String,
    pub display_path: String,
    pub group_tag: u32,
    /// The group's definition name, shared through [`intern_group_name`]: a
    /// kit holds tens of thousands of entries but only about 150 distinct
    /// names, so every entry of one group points at one allocation and a
    /// clone of the entry copies a pointer, not the name.
    pub group_name: Option<Arc<str>>,
    pub location: TagEntryLocation,
}

/// The one shared copy of the group name `name`.
///
/// Process-wide, because entries of every source and kit carry names from the
/// same small set (the definitions' group names, about 150 per game), and an
/// entry built by one source is cloned into another's list. The set only
/// grows by a name the first time it is seen, so it stays bounded by the
/// names the definitions and the index rows actually hold. The string is the
/// name exactly as given: the index, session and preferences read and write
/// the same text they always did.
pub fn intern_group_name(name: &str) -> Arc<str> {
    static NAMES: std::sync::OnceLock<std::sync::Mutex<HashSet<Arc<str>>>> = std::sync::OnceLock::new();
    let mut names = NAMES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(shared) = names.get(name) {
        return Arc::clone(shared);
    }
    let shared: Arc<str> = Arc::from(name);
    names.insert(Arc::clone(&shared));
    shared
}

/// `group_tag`'s name in `names`, as the shared copy [`TagEntry::group_name`]
/// holds.
pub fn indexed_group_name(names: &TagNameIndex, group_tag: u32) -> Option<Arc<str>> {
    names.name_for(group_tag).map(intern_group_name)
}

#[derive(Clone)]
/// Physical storage backing a [`TagEntry`].
/// The location is interpreted only together with the owning [`TagSource`]; a
/// loose path does not by itself carry the game definitions needed to parse it.
pub enum TagEntryLocation {
    LooseFile(PathBuf),
    Monolithic {
        name: String,
        group_tag: u32,
    },
    /// A tag inside a mounted UE5 IoStore container (Halo: Campaign Evolved).
    /// `container` indexes the owning [`TagSource::IoStoreContainerSet`]'s
    /// `containers` (its provenance — which pak the tag came from, needed by the
    /// write/repack path). `rel_path` is the container-relative path of the
    /// `.ubulk` payload in its **original case** (the IoStore directory index is
    /// case-sensitive), whose bytes are a self-describing Reach MCC tag.
    Container {
        container: usize,
        rel_path: String,
    },
    /// A brand-new Campaign Evolved tag that does not exist in any mounted pak
    /// yet — it lives only in memory (the open [`TagDocument`]) until the user
    /// Saves (writes a new `_P` override container) or Exports a Mod. There is
    /// no backing `.ubulk` to read, so the document is authoritative.
    ///
    /// `template` says where the package wrapper comes from. `package` is the
    /// target UE package path `"/Game/Tags/<rel>-<group>"`.
    NewContainer {
        template: NewContainerTemplate,
        package: String,
        group_tag: u32,
    },
}

/// Where a brand-new Campaign Evolved tag's Unreal `.uasset` wrapper comes from.
///
/// Cloning a same-group tag was the only option for a long time, which meant a
/// group the game ships no tag of could not be authored at all — 26 of the 140
/// defined groups, `cinematic_scene` among them. The wrapper is derivable for
/// exactly those groups, so the source of it is a choice now rather than a
/// precondition.
#[derive(Clone, Debug)]
pub enum NewContainerTemplate {
    /// An existing same-group tag's `.uasset` in a mounted container, cloned
    /// and given the new tag's identity. `container` indexes the owning
    /// [`TagSource::IoStoreContainerSet`]'s `containers`.
    Donor { container: usize, rel_path: String },
    /// No tag of this group ships, so the wrapper is derived from the group's
    /// own rules by `blam_tags::iostore::asset::tag_package`. Only possible for
    /// a group whose class adds nothing over `BlamTagDataAssetBase`; the group
    /// long name is carried because deriving needs it and `group_tag` alone
    /// cannot produce it.
    Derived { group: String },
    /// A copy of a shipped tag, made by Save As: that tag's own `.uasset`
    /// (`rel_path` in `container`), kept with the Unreal bindings it carries.
    /// `source` is that tag's project identity, which finds it again after a
    /// remount. A donor will not do in its place: another tag's wrapper would
    /// bind the copy to that tag's assets.
    Copy {
        container: usize,
        rel_path: String,
        source: String,
    },
}

#[derive(Clone)]
/// The source-aware context required to read tags correctly.
///
/// Classic loose tags must retain the `LooseFolder` game and definitions root;
/// they cannot be treated as self-describing MCC tag bytes.
/// Clones deliberately share monolithic cache storage while keeping loose-file
/// parsing context explicit.
pub enum TagSource {
    SingleFile {
        path: PathBuf,
    },
    LooseFolder {
        root: PathBuf,
        game: Option<GameId>,
        definitions_root: PathBuf,
    },
    MonolithicCache {
        root: PathBuf,
        cache: Arc<MonolithicCache>,
    },
    /// One or more mounted UE5 IoStore containers (`.utoc`/`.ucas`) presented as
    /// a single read-only virtual filesystem of Reach tags. `root` is the `Paks`
    /// directory; `containers` are the individual mounted packs (base + level
    /// chunks), each shared behind an `Arc` so reads don't reopen or re-mmap.
    IoStoreContainerSet {
        root: PathBuf,
        containers: Vec<MountedContainer>,
        /// Tag-reference → container payload lookup, built at mount time so
        /// resolving a reference agrees with the browser tree by construction.
        index: Arc<ContainerTagIndex>,
        /// Cooked package-name lookup over the same containers, for following
        /// UE package imports (Campaign Evolved's audio binding).
        packages: Arc<ContainerPackageIndex>,
        /// Where the *game's own* copy of each mounted tag lives, ignoring any
        /// mod mounted over it. The mount layers mods last-wins, exactly as the
        /// game does, so without this the only reachable copy of a modded tag is
        /// the mod's — and every "what does this change about the game?"
        /// question answered itself with "nothing".
        shipped: Arc<ShippedTagIndex>,
    },
}

/// One mounted IoStore pack within a [`TagSource::IoStoreContainerSet`]. Carries
/// provenance (`utoc_path`, `chunk_label`) so the write/repack path knows
/// exactly which container/chunk a tag belongs to.
#[derive(Clone)]
pub struct MountedContainer {
    pub utoc_path: PathBuf,
    /// e.g. `pakchunk240-WinGDK` — the pak this tag was read from.
    pub chunk_label: String,
    /// Whether this is a mod rather than one of the game's own packs. Mods mount
    /// last and win every collision, so this is what separates "the game ships
    /// it this way" from "something installed here changed it".
    pub is_mod: bool,
    pub archive: Arc<IoStoreArchive>,
}

/// The game's own copy of each mounted tag payload: container-relative path
/// (lowercased) → the highest-priority **non-mod** container carrying it.
///
/// Keyed by path rather than by tag identity because a mod's entries are
/// recovered from the very containers it overrides, so both sides name the same
/// payload by the same path. A path absent here is a tag that only a mod
/// provides — there is nothing shipped to compare it against.
#[derive(Clone, Default)]
pub struct ShippedTagIndex {
    by_path: HashMap<String, usize>,
}

impl ShippedTagIndex {
    /// Record a payload carried by one of the game's own packs. Later inserts
    /// win, matching the mount loop's later-pack override.
    pub fn insert(&mut self, rel_path: &str, container: usize) {
        self.by_path
            .insert(rel_path.to_ascii_lowercase(), container);
    }

    pub fn container_for(&self, rel_path: &str) -> Option<usize> {
        self.by_path.get(&rel_path.to_ascii_lowercase()).copied()
    }

    /// Forget a payload that is no longer in any pack. The mount's later-pack
    /// layering is not reconstructed: a path that another pack still provides is
    /// re-learned on the next mount, and until then it reads as mod-only, which
    /// is the safe direction — it claims nothing about what the game ships.
    pub fn remove(&mut self, rel_path: &str) -> bool {
        self.by_path
            .remove(&rel_path.to_ascii_lowercase())
            .is_some()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.by_path.is_empty()
    }
}

/// Maps a tag reference (group + Halo-relative path) to the container payload
/// the mount resolved it to. Keyed identically to `build_container_set`'s
/// dedup key, so lookups agree with the browser tree by construction (and
/// inherit its later-pack-wins layering for free).
#[derive(Clone, Default)]
pub struct ContainerTagIndex {
    by_key: HashMap<String, (usize, String)>, // key -> (container index, original-case rel_path)
}

/// Normalize a tag reference into the key `build_container_set` dedups on:
/// strip NULs (references can carry them), trim, lowercase, and prefix the
/// group FOURCC. Mirrors the `logical` normalization at mount time.
pub fn container_ref_key(group_tag: u32, reference: &str) -> String {
    let normalized = reference.replace('\u{0}', "").trim().to_ascii_lowercase();
    format!("{group_tag:08x}:{normalized}")
}

impl ContainerTagIndex {
    /// Record a mounted tag payload, keyed by group + logical path. Later
    /// inserts win, matching the mount loop's later-pack override.
    pub fn insert(&mut self, key: String, container: usize, rel_path: String) {
        self.by_key.insert(key, (container, rel_path));
    }

    /// The container the payload under the dedup `key` is read from now.
    pub(crate) fn container_for(&self, key: &str) -> Option<usize> {
        self.by_key.get(key).map(|(container, _)| *container)
    }

    pub fn lookup(&self, group_tag: u32, reference: &str) -> Option<(usize, &str)> {
        let key = container_ref_key(group_tag, reference);
        if let Some((c, p)) = self.by_key.get(&key) {
            return Some((*c, p.as_str()));
        }
        // Campaign Evolved's cook moves a level's generated tags — the
        // scenario, its structure BSPs, their lighting info — into a
        // `_Generated_` folder, but the references baked into the tag data
        // still carry the pre-cook path: `c10.scenario` points its
        // `structure bsps[]` at `levels\halo1\solo\c10\level_a` while the
        // payload mounts as `levels\halo1\solo\c10\_generated_\level_a`.
        // Retry through that folder when the literal path misses.
        //
        // A fallback rather than an alias inserted at mount: the exact key
        // still wins, so a real tag sitting at the un-generated path is never
        // shadowed by its `_Generated_` neighbour.
        let (prefix, leaf) = key.rsplit_once(tag_path::SEPARATOR)?;
        self.by_key
            .get(&format!("{prefix}\\_generated_\\{leaf}"))
            .map(|(c, p)| (*c, p.as_str()))
    }

    /// Forget a payload that no longer exists. Takes the already-normalized
    /// dedup key, as [`ContainerTagIndex::insert`] does, so an add and a remove
    /// address the same row.
    pub fn remove(&mut self, key: &str) -> bool {
        self.by_key.remove(key).is_some()
    }
}

/// Maps a cooked UE package name (`/Game/...`, lowercased) to the container
/// payload holding it.
///
/// [`ContainerTagIndex`] only covers `.ubulk` tag payloads, which is all the
/// tag editor needs. Campaign Evolved's audio, though, is reached by following
/// *package imports* out of a tag's `.uasset` wrapper — tag → `BlamAudioSound`
/// → `AkAudioEvent` — and those intermediates are ordinary cooked packages with
/// no tag payload at all. This is the sibling index that makes those hops
/// resolvable.
#[derive(Clone, Default)]
pub struct ContainerPackageIndex {
    /// Every container providing each package, in container (mount) order.
    /// The last is the one that is read, as it is for tags: a mod mounts after
    /// the game and overrides what it ships.
    by_package: HashMap<String, Vec<(usize, String)>>,
}

/// Cooked container path → lowercased UE package name, e.g.
/// `Meteorite/Content/Tags/sound/x-sound.uasset` → `/game/tags/sound/x-sound`.
/// The engine's own derivation, so the tag browser and the Chimp workspace name
/// a package the same way: a project's `Content/` mounts at `/game`, a plugin's
/// at `/<plugin>`, and maps (`.umap`) are packages too. `None` for anything that
/// isn't a `.uasset` or `.umap` under a `Content/` root.
pub fn container_package_name(path: &str) -> Option<String> {
    blam_tags::iostore::world::package_name_from_entry(path).map(|(lowercased, _)| lowercased)
}

impl ContainerPackageIndex {
    /// Record that `container` provides a cooked package, replacing what that
    /// container provided before.
    ///
    /// The latest-mounted container wins, as it does for tags. This used to
    /// keep the first insert, which is the base game: a mod's copy of a
    /// package was ignored, so a modded tag read its `.ubulk` from the mod and
    /// its `.uasset` wrapper from the game.
    ///
    /// `package` is lowercased here, as [`Self::lookup`] and [`Self::remove`]
    /// lowercase theirs.
    pub fn insert(&mut self, mut package: String, container: usize, rel_path: String) {
        package.make_ascii_lowercase();
        let layers = self.by_package.entry(package).or_default();
        layers.retain(|(existing, _)| *existing != container);
        let at = layers.partition_point(|(existing, _)| *existing < container);
        layers.insert(at, (container, rel_path));
    }

    /// Record a package of a container mounted after the rest, placed below
    /// the layers from containers `outranks` says sort after it in the mount
    /// order, so the mount order, not the order of mounting, picks the copy
    /// that is read.
    pub(crate) fn insert_below(
        &mut self,
        mut package: String,
        container: usize,
        rel_path: String,
        outranks: impl Fn(usize) -> bool,
    ) {
        package.make_ascii_lowercase();
        let layers = self.by_package.entry(package).or_default();
        layers.retain(|(existing, _)| *existing != container);
        let above = layers.iter().rev().take_while(|(existing, _)| outranks(*existing)).count();
        let at = layers.len() - above;
        layers.insert(at, (container, rel_path));
    }

    /// Resolve a `/Game/...` package name (any case) to its container payload.
    pub fn lookup(&self, package: &str) -> Option<(usize, &str)> {
        self.by_package
            .get(&package.to_ascii_lowercase())
            .and_then(|layers| layers.last())
            .map(|(c, p)| (*c, p.as_str()))
    }

    /// Forget that `container` provides a package. Another container that
    /// also provides it — the game under a mod's deleted override — is read
    /// from then on.
    pub fn remove(&mut self, package: &str, container: usize) -> bool {
        let key = package.to_ascii_lowercase();
        let Some(layers) = self.by_package.get_mut(&key) else {
            return false;
        };
        let before = layers.len();
        layers.retain(|(existing, _)| *existing != container);
        let removed = layers.len() != before;
        if layers.is_empty() {
            self.by_package.remove(&key);
        }
        removed
    }

    /// Number of indexed packages, which the container tests assert on; the
    /// app itself only ever looks up.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.by_package.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.by_package.is_empty()
    }
}

impl TagSource {
    /// The game its tags are for, where it says. Mounted containers only ever
    /// hold Campaign Evolved's; a single file and a cache do not know.
    pub fn game(&self) -> Option<GameId> {
        match self {
            TagSource::LooseFolder { game, .. } => *game,
            TagSource::IoStoreContainerSet { .. } => Some(GameId::CampaignEvolved),
            _ => None,
        }
    }

    /// The definitions folder a loose folder reads its tags with; `None` for
    /// every other source.
    pub fn definitions_root(&self) -> Option<&Path> {
        match self {
            TagSource::LooseFolder { definitions_root, .. } => Some(definitions_root),
            _ => None,
        }
    }

    /// A loose folder's tags folder; `None` for every other source.
    pub fn loose_root(&self) -> Option<&Path> {
        match self {
            TagSource::LooseFolder { root, .. } => Some(root),
            _ => None,
        }
    }

    /// Whether this is a loose tags folder, the one source whose files can
    /// be changed in place.
    pub fn is_loose_folder(&self) -> bool {
        matches!(self, TagSource::LooseFolder { .. })
    }

    /// Whether this is a set of mounted Campaign Evolved containers.
    pub fn is_container_set(&self) -> bool {
        matches!(self, TagSource::IoStoreContainerSet { .. })
    }

    pub fn origin_label(&self) -> String {
        match self {
            TagSource::SingleFile { path } => format!("File: {}", path.display()),
            TagSource::LooseFolder { root, .. } => format!("Folder: {}", root.display()),
            TagSource::MonolithicCache { root, .. } => {
                format!("Monolithic cache: {}", root.display())
            }
            TagSource::IoStoreContainerSet {
                root, containers, ..
            } => {
                format!("Containers ({}): {}", containers.len(), root.display())
            }
        }
    }

    /// The path this source was mounted from: a file for a single tag, a
    /// directory for everything else. Identifies the source across runs, which
    /// is what per-source sidecars key on.
    pub fn root_path(&self) -> &Path {
        match self {
            TagSource::SingleFile { path } => path,
            TagSource::LooseFolder { root, .. } => root,
            TagSource::MonolithicCache { root, .. } => root,
            TagSource::IoStoreContainerSet { root, .. } => root,
        }
    }

    /// Resolve a tag reference against mounted containers, returning the parsed
    /// tag. Errors for non-container sources or an unresolved reference. This is
    /// the same read the browser performs for a `TagEntryLocation::Container`.
    pub fn read_container_tag_by_ref(&self, group_tag: u32, reference: &str) -> Result<TagFile> {
        let TagSource::IoStoreContainerSet {
            containers, index, ..
        } = self
        else {
            anyhow::bail!("tag-reference resolution requires a container source");
        };
        let (container, rel_path) = index.lookup(group_tag, reference).ok_or_else(|| {
            anyhow!(
                "{reference} ({}) not found in mounted containers",
                format_group_tag(group_tag)
            )
        })?;
        let mounted = containers
            .get(container)
            .context("container index out of range")?;
        let bytes = mounted
            .archive
            .read(rel_path)
            .map_err(|e| anyhow!("failed to read {rel_path} from container: {e}"))?;
        parse_container_tag(&bytes, rel_path)
    }
}

/// Browser and index state associated with the currently loaded source.
///
/// `entries` is the lazily materialized browser subset, while `all_entries` is
/// the authoritative completed scan used by global filtering and group views.
/// Code must not interpret an empty `all_entries` as an empty loose folder while
/// a scan is pending.
/// A source's browser entries, with a revision that any mutable access moves.
/// What caches work drawn from the entries (the reference picker's matches)
/// keys on the revision: an entry list's address and length survive a rename
/// (remove, then insert sorted), and a cache keyed on them served indices into
/// a list that had changed under it. Moving on access, not on change, means no
/// write can forget to.
#[derive(Clone, Default)]
pub struct RevisedEntries {
    list: SharedEntries,
    revision: u64,
}

impl RevisedEntries {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The list itself, shared: a snapshot for a worker or a cache that costs
    /// one reference count, not a copy. See [`SharedEntries`].
    pub fn shared(&self) -> Arc<Vec<TagEntry>> {
        self.list.shared()
    }
}

/// An entry list shared by reference count, copied only when written while
/// something else still holds it.
///
/// Snapshots of a source's lists (the browser's filter caches, the refactor,
/// search and reference workers) were deep copies, four heap strings per tag,
/// made on the UI thread per generation and per job; on a 60,000-tag kit that
/// was about 240,000 allocations each time. A snapshot is now
/// [`Self::shared`], and a write goes through [`Arc::make_mut`]: the source
/// gets its own copy only if a snapshot is still alive, so a snapshot never
/// sees a later edit, the same as when it was a copy.
#[derive(Clone, Default)]
pub struct SharedEntries(Arc<Vec<TagEntry>>);

impl SharedEntries {
    /// The list, shared with whoever holds this one.
    pub fn shared(&self) -> Arc<Vec<TagEntry>> {
        Arc::clone(&self.0)
    }
}

impl From<Vec<TagEntry>> for SharedEntries {
    fn from(list: Vec<TagEntry>) -> Self {
        Self(Arc::new(list))
    }
}

impl From<Arc<Vec<TagEntry>>> for SharedEntries {
    fn from(list: Arc<Vec<TagEntry>>) -> Self {
        Self(list)
    }
}

impl<'a> IntoIterator for &'a SharedEntries {
    type Item = &'a TagEntry;
    type IntoIter = std::slice::Iter<'a, TagEntry>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl std::ops::Deref for SharedEntries {
    type Target = Vec<TagEntry>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for SharedEntries {
    fn deref_mut(&mut self) -> &mut Self::Target {
        Arc::make_mut(&mut self.0)
    }
}

impl<'a> IntoIterator for &'a RevisedEntries {
    type Item = &'a TagEntry;
    type IntoIter = std::slice::Iter<'a, TagEntry>;
    fn into_iter(self) -> Self::IntoIter {
        self.list.iter()
    }
}

impl From<Vec<TagEntry>> for RevisedEntries {
    fn from(list: Vec<TagEntry>) -> Self {
        let mut entries = Self::default();
        *entries = list;
        entries
    }
}

impl std::ops::Deref for RevisedEntries {
    type Target = Vec<TagEntry>;
    fn deref(&self) -> &Self::Target {
        &self.list
    }
}

impl std::ops::DerefMut for RevisedEntries {
    fn deref_mut(&mut self) -> &mut Self::Target {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        self.revision = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        &mut self.list
    }
}

/// What a source carried on past without telling anyone: a game's group
/// names that would not load, an entry-index row that could not be written.
///
/// Shared between the source and the index row writer's thread, so a write
/// queued for a source can report back to it; the app takes them each frame
/// and shows them ([`Self::take`]). Each clone adds to the same list.
#[derive(Clone, Debug, Default)]
pub struct SourceNotices(Arc<std::sync::Mutex<Vec<String>>>);

impl SourceNotices {
    /// Report `notice`.
    pub fn push(&self, notice: impl Into<String>) {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(notice.into());
    }

    /// Every notice reported since the last take, oldest first.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }
}

pub struct LoadedSourceData {
    pub label: String,
    pub source: TagSource,
    pub names: TagNameIndex,
    /// The game, which also names the index cache file. None for
    /// single-file and monolithic sources.
    pub game: Option<GameId>,
    /// Lazily-expanded entries for the folder tree (LooseFolder) or all
    /// entries for Monolithic / SingleFile sources.
    pub entries: RevisedEntries,
    pub tree: TagTree,
    /// Built from `all_entries` once a background scan completes, or from
    /// `entries` for non-lazy sources (Monolithic / SingleFile).
    pub group_tree: TagTree,
    /// Full entry set from a completed background scan (or a loaded cache).
    /// Empty until populated. Groups mode and filtered search read from this.
    pub all_entries: SharedEntries,
    /// Reverse dependency cache for loose-folder sources. Built lazily by
    /// folder moves so future refactors can touch only dependent tags.
    /// Shared, so a worker can read it while the UI thread goes on: a change
    /// copies it only while such a reader still holds it.
    pub reverse_dependencies: Option<Arc<ReverseDependencyIndex>>,
    pub initial_tag: Option<(String, TagFile)>,
    /// Where each looked-up key was last found. See [`Self::entry_for_key`].
    pub key_hints: EntryKeyHints,
    /// A full scan (or refresh) has installed `all_entries`. An empty
    /// `all_entries` alone cannot say this: it is also what an empty folder
    /// scans to, and reading it as "not scanned" made an empty folder rescan
    /// forever.
    pub complete_scan: bool,
    /// The kit folders a profile chose, for a kit that names its own tags or
    /// data folder. `None` derives them from the tags folder; see
    /// [`Self::kit_layout`].
    pub chosen_kit_layout: Option<KitLayout>,
    /// Problems the load and the source's later index writes went past; see
    /// [`SourceNotices`].
    pub notices: SourceNotices,
}

#[cfg(test)]
thread_local! {
    /// Fallback scans this thread has made, for tests that bound them.
    static KEY_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A hint cache from tag key to its position in `entries` or `all_entries`.
///
/// Key lookups were a linear scan of both lists, made every frame (tab labels,
/// tag panes), per search hit, and per exported key, over tens of thousands of
/// entries. The lists are mutated in many places, including the browser's lazy
/// loader, so a map every mutation had to maintain would go stale the first
/// time one forgot. A hint is instead checked against the list before it is
/// trusted, and a miss or a stale hint falls back to the scan and records what
/// it found: a lookup is never wrong, and is only ever as slow as it used to be.
#[derive(Default)]
pub struct EntryKeyHints(std::sync::Mutex<HashMap<String, (EntryList, usize)>>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryList {
    /// `entries`, the browser's lazily loaded subset (every entry, for
    /// container and single-file sources).
    Lazy,
    /// `all_entries`, a loose folder's completed scan.
    All,
}

/// The three folders of a loose editing kit: the kit root (where its tools live
/// and run from), its tags folder, and its data folder.
///
/// This is the one place a kit's root and data folder are worked out from its
/// tags folder. Everything that needs either asks [`LoadedSourceData::kit_layout`]
/// instead of taking the tags folder's parent or appending `data` itself, so the
/// rule can change in one place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KitLayout {
    pub root: PathBuf,
    pub tags: PathBuf,
    pub data: PathBuf,
}

impl KitLayout {
    /// The layout around a tags folder: its parent is the kit root, and the
    /// data folder is `<root>/data`, whether or not it exists yet. `None` for a
    /// tags folder with no parent.
    pub fn from_tags_folder(tags: &Path) -> Option<Self> {
        let root = tags.parent()?.to_path_buf();
        Some(Self {
            data: root.join("data"),
            tags: tags.to_path_buf(),
            root,
        })
    }

    /// The data folder for `language`: the data folder itself for the default
    /// language, otherwise its `_<language>` sibling (`data` → `data_french`),
    /// which is where the tools read and write non-default languages.
    pub fn data_for_language(&self, language: Option<&str>) -> PathBuf {
        let Some(language) = language else {
            return self.data.clone();
        };
        let mut name = self
            .data
            .file_name()
            .map(std::ffi::OsStr::to_os_string)
            .unwrap_or_else(|| "data".into());
        name.push(format!("_{language}"));
        self.data.with_file_name(name)
    }

    /// Whether the data folder is the root's own `data` folder.
    pub fn data_is_root_data_folder(&self) -> bool {
        self.data
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("data"))
            && self.data.parent() == Some(self.root.as_path())
    }

    /// Whether the tags folder is the root's own `tags` folder, the only one the
    /// Halo 3-era tools can see: they open `tags\...` relative to the folder they
    /// run in and take no option to look elsewhere.
    pub fn tags_is_root_tags_folder(&self) -> bool {
        self.tags
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("tags"))
            && self.tags.parent() == Some(self.root.as_path())
    }
}

#[cfg(test)]
impl LoadedSourceData {
    /// A source for a test: `source` holding `entries`, fully scanned, with
    /// nothing else filled in. A test that needs more sets it by struct
    /// update instead of spelling out every field.
    pub(crate) fn for_test(source: TagSource, entries: Vec<TagEntry>) -> Self {
        Self {
            label: "test source".to_owned(),
            source,
            names: TagNameIndex::default(),
            game: None,
            entries: entries.clone().into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: entries.into(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: true,
            chosen_kit_layout: None,
            notices: SourceNotices::default(),
        }
    }

    /// A completed load of `entries` from `source` for `game`, under `label`:
    /// the trees built from the entries, fully scanned. What a test that
    /// installs a kit of its own hands over; one that needs another tree
    /// (a folder's directory tree) sets it by struct update.
    pub(crate) fn for_entries(
        label: impl Into<String>,
        source: TagSource,
        game: Option<GameId>,
        names: TagNameIndex,
        entries: Vec<TagEntry>,
    ) -> Self {
        Self {
            label: label.into(),
            names,
            game,
            tree: build_tree(&entries),
            group_tree: build_group_tree(&entries),
            ..Self::for_test(source, entries)
        }
    }

    /// [`Self::for_test`] for a loose folder at `root`, with no game.
    pub(crate) fn loose_for_test(root: PathBuf, entries: Vec<TagEntry>) -> Self {
        Self::for_test(
            TagSource::LooseFolder {
                root,
                game: None,
                definitions_root: PathBuf::new(),
            },
            entries,
        )
    }
}

impl LoadedSourceData {
    /// This source's editing-kit layout, for a loose folder; `None` for every
    /// other kind of source, which has no kit root or data folder.
    pub fn kit_layout(&self) -> Option<KitLayout> {
        match &self.source {
            TagSource::LooseFolder { root, .. } => self
                .chosen_kit_layout
                .clone()
                .or_else(|| KitLayout::from_tags_folder(root)),
            _ => None,
        }
    }

    /// Add `entry`, or replace the entry that has its key, and keep both lists,
    /// both trees and the on-disk entry index in step with it (the index row
    /// is written on the index row writer's thread, see [`IndexRowWrite`]).
    ///
    /// This is the one way to put a single tag into a loaded source. There
    /// used to be about eight hand-written versions, and they disagreed: some
    /// inserted in `natural_key` order, some pushed and then re-sorted by a
    /// case-sensitive `display_path` comparison (which breaks the order
    /// `insert_entry_sorted` relies on), some did not sort at all, and most
    /// rewrote the whole entry index, a stat per tag, on the UI thread.
    ///
    /// For a loose folder, `entries` is the browser's lazy list and trees hold
    /// positions in it, so an entry is replaced where it is or appended, never
    /// inserted in the middle. Everywhere else `entries` is the full list and
    /// stays sorted.
    pub fn upsert_entry(&mut self, entry: TagEntry, pending_folders: &[String]) {
        self.upsert_entries([entry], pending_folders);
    }

    /// [`Self::upsert_entry`] for several entries, in order, with the trees
    /// rebuilt once for the lot rather than once per entry.
    pub fn upsert_entries(&mut self, entries: impl IntoIterator<Item = TagEntry>, pending_folders: &[String]) {
        let mut placed = false;
        for entry in entries {
            self.place_entry(entry);
            placed = true;
        }
        if !placed {
            return;
        }
        if self.source.is_loose_folder() {
            self.group_tree = build_group_tree(self.full_entry_set());
        } else {
            self.rebuild_trees(pending_folders);
        }
    }

    /// [`Self::upsert_entry`]'s lists, the loaded folder tree and the entry
    /// index, without rebuilding the group tree (or, outside a loose folder,
    /// the folder tree).
    ///
    /// The entry is copied once for each further place that keeps it (the
    /// full list, the index row writer), never for the last one.
    fn place_entry(&mut self, entry: TagEntry) {
        // An empty `all_entries` is a folder not scanned yet, unless its scan
        // completed and found nothing: then this is its first tag, and leaving
        // it out kept the list empty for good. Before a scan the scan will find
        // it, and there is no index to add it to (`upsert_entry_index_row` will
        // not create one).
        let in_full_list = self.complete_scan || !self.all_entries.is_empty();
        if in_full_list {
            self.all_entries.retain(|existing| existing.key != entry.key);
            insert_entry_sorted(&mut self.all_entries, entry.clone());
        }
        if let Some(root) = self.source.loose_root() {
            if in_full_list && let Some(game) = self.game {
                write_index_row_soon(
                    IndexRowWrite::Upsert { game, root: root.to_path_buf(), entry: entry.clone() },
                    &self.notices,
                );
            }
            let index = match self.entries.iter().position(|existing| existing.key == entry.key) {
                Some(index) => {
                    self.entries[index] = entry;
                    index
                }
                None => {
                    self.entries.push(entry);
                    self.entries.len() - 1
                }
            };
            // The loaded folders keep their rows: only the entry's own folder
            // gains it (see `insert_loaded_folder_entry`).
            tree::insert_loaded_folder_entry(&mut self.tree, root, &self.entries, index);
            return;
        }
        self.entries.retain(|existing| existing.key != entry.key);
        insert_entry_sorted(&mut self.entries, entry);
    }

    /// Remove the entry with `key` from both lists, both trees and the on-disk
    /// entry index (written on the index row writer's thread, see
    /// [`IndexRowWrite`]). Whether there was one.
    pub fn remove_entry(&mut self, key: &str, pending_folders: &[String]) -> bool {
        let before = self.entries.len() + self.all_entries.len();
        let loose = self.source.is_loose_folder();
        if loose {
            tree::remove_loaded_folder_entry(&mut self.tree, &mut self.entries, key);
        } else {
            self.entries.retain(|entry| entry.key != key);
        }
        self.all_entries.retain(|entry| entry.key != key);
        let removed = self.entries.len() + self.all_entries.len() != before;
        if let (TagSource::LooseFolder { root, .. }, Some(game)) =
            (&self.source, self.game)
        {
            write_index_row_soon(
                IndexRowWrite::Delete { game, root: root.clone(), key: key.to_owned() },
                &self.notices,
            );
        }
        if loose {
            // Deleting a file leaves its directories intact. Rebuilding the
            // lazy tree would unload their rows for a frame and clamp the
            // browser's scroll offset to the top before they load again.
            self.group_tree = build_group_tree(self.full_entry_set());
        } else {
            self.rebuild_trees(pending_folders);
        }
        removed
    }

    /// Rebuild the folder and group trees after a change to the lists. A loose
    /// folder's tree is re-read from disk (it is lazy, and positions in the
    /// lazy list may have moved); other sources rebuild theirs from `entries`.
    fn rebuild_trees(&mut self, pending_folders: &[String]) {
        if let Some(root) = self.source.loose_root() {
            if let Ok(tree) = build_folder_directory_tree(root) {
                self.tree = tree;
            }
        } else {
            rebuild_folder_tree(self, pending_folders);
        }
        self.group_tree = build_group_tree(self.full_entry_set());
    }

    /// The entry with `key`, from `entries` first and then `all_entries`.
    pub fn entry_for_key(&self, key: &str) -> Option<&TagEntry> {
        let list = |which: EntryList| match which {
            EntryList::Lazy => &**self.entries,
            EntryList::All => &**self.all_entries,
        };
        let hint = self
            .key_hints
            .0
            .lock()
            .ok()
            .and_then(|hints| hints.get(key).copied());
        if let Some((which, index)) = hint
            && let Some(entry) = list(which).get(index)
            && entry.key == key
        {
            return Some(entry);
        }
        #[cfg(test)]
        KEY_SCANS.with(|scans| scans.set(scans.get() + 1));
        let found = self
            .entries
            .iter()
            .position(|entry| entry.key == key)
            .map(|index| (EntryList::Lazy, index))
            .or_else(|| {
                self.all_entries
                    .iter()
                    .position(|entry| entry.key == key)
                    .map(|index| (EntryList::All, index))
            });
        if let Ok(mut hints) = self.key_hints.0.lock() {
            match found {
                Some(location) => {
                    hints.insert(key.to_owned(), location);
                }
                None => {
                    hints.remove(key);
                }
            }
        }
        found.map(|(which, index)| &list(which)[index])
    }

    /// The complete entry set, for callers that must see every tag rather than
    /// the browser's lazy subset. A loose folder fills `all_entries` from its
    /// background scan; a container mount enumerates every tag into `entries`
    /// up front and leaves `all_entries` empty. Only meaningful once the source
    /// is fully enumerated — a loose folder mid-scan returns the partial
    /// `entries`, so gate on the scan (or on an index built from it) first.
    pub fn full_entry_set(&self) -> &[TagEntry] {
        if self.all_entries.is_empty() {
            &self.entries
        } else {
            &self.all_entries
        }
    }

    /// [`Self::full_entry_set`], shared rather than borrowed, for a snapshot
    /// that outlives the borrow (a worker, a cache). See [`SharedEntries`].
    pub fn shared_full_entry_set(&self) -> Arc<Vec<TagEntry>> {
        if self.all_entries.is_empty() {
            self.entries.shared()
        } else {
            self.all_entries.shared()
        }
    }
}

/// Result of reconciling a cached folder index with current files on disk.
/// `changed` describes index membership or fingerprints, not tag contents.
#[cfg_attr(test, derive(Default))]
pub struct EntryIndexRefresh {
    pub entries: Vec<TagEntry>,
    pub changed: bool,
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    /// Positions in [`Self::entries`] of the entries added or changed since
    /// the cached index: the only ones whose index rows and references need
    /// rewriting. Read them through [`Self::touched_entries`].
    pub touched: Vec<usize>,
    /// Keys the cached index had that are gone, or no longer tags.
    pub removed_keys: Vec<String>,
    /// References of each touched tag, read by whoever applies the refresh.
    /// Empty from [`crate::core::source::refresh_entry_index`] itself.
    pub touched_dependencies: Vec<(String, Vec<DependencyRef>)>,
    /// What could not be read or written while applying the refresh to the
    /// on-disk indexes, for the status line. Empty from the refresh itself.
    pub errors: Vec<String>,
}

impl EntryIndexRefresh {
    /// The entries added or changed since the cached index, in
    /// [`Self::touched`] order.
    pub fn touched_entries(&self) -> impl Iterator<Item = &TagEntry> {
        self.touched.iter().map(|&index| &self.entries[index])
    }
}

#[cfg(test)]
impl EntryIndexRefresh {
    /// A refresh that found `entries` and nothing more: no counts, touched or
    /// removed keys, dependencies or errors.
    pub(crate) fn of(entries: Vec<TagEntry>, changed: bool) -> Self {
        Self { entries, changed, ..Self::default() }
    }

    /// [`Self::of`] for a refresh that changed the index.
    pub(crate) fn changed(entries: Vec<TagEntry>) -> Self {
        Self::of(entries, true)
    }

    /// [`Self::changed`] with every one of `entries` touched.
    pub(crate) fn all_touched(entries: Vec<TagEntry>) -> Self {
        Self { touched: (0..entries.len()).collect(), ..Self::changed(entries) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EntryFingerprint {
    size: u64,
    modified_secs: u64,
    modified_nanos: u32,
}

#[derive(Clone, Debug, Default)]
/// Bidirectional lookup between tags and the tag references they contain.
/// Paths are normalized into stable dependency keys; both directions must be
/// updated together when a tag is replaced or removed.
pub struct ReverseDependencyIndex {
    by_tag: BTreeMap<String, Vec<DependencyRef>>,
    by_dependency: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// One normalized outbound tag reference recorded in the dependency index.
pub struct DependencyRef {
    pub group_tag: u32,
    pub rel_path: String,
}

impl ReverseDependencyIndex {
    pub fn set_tag_dependencies<I>(&mut self, tag_key: String, deps: I)
    where
        I: IntoIterator<Item = DependencyRef>,
    {
        self.clear_tag(&tag_key);
        let mut deps = deps.into_iter().collect::<Vec<_>>();
        // Each key built once, not twice per comparison.
        deps.sort_by_cached_key(|dep| dependency_key(dep.group_tag, &dep.rel_path));
        deps.dedup_by(|a, b| {
            a.group_tag == b.group_tag && a.rel_path.eq_ignore_ascii_case(&b.rel_path)
        });
        for dep in &deps {
            let key = dependency_key(dep.group_tag, &dep.rel_path);
            let tags = self.by_dependency.entry(key).or_default();
            // Kept sorted by inserting in place: a shared target (globals, a
            // common shader) has thousands of dependents, and a push plus a
            // whole sort for each one was quadratic over an index load.
            if let Err(at) = tags.binary_search(&tag_key) {
                tags.insert(at, tag_key.clone());
            }
        }
        self.by_tag.insert(tag_key, deps);
    }

    pub fn clear_tag(&mut self, tag_key: &str) {
        let Some(deps) = self.by_tag.remove(tag_key) else {
            return;
        };
        for dep in deps {
            let key = dependency_key(dep.group_tag, &dep.rel_path);
            if let Some(tags) = self.by_dependency.get_mut(&key) {
                tags.retain(|existing| existing != tag_key);
                if tags.is_empty() {
                    self.by_dependency.remove(&key);
                }
            }
        }
    }

    pub fn dependents_for(&self, group_tag: u32, rel_path: &str) -> &[String] {
        self.by_dependency
            .get(&dependency_key(group_tag, rel_path))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// The dependencies a tag declares (what it references).
    pub fn dependencies_of(&self, tag_key: &str) -> &[DependencyRef] {
        self.by_tag.get(tag_key).map(Vec::as_slice).unwrap_or(&[])
    }

    /// An indexed tag with no references is distinct from a tag not read yet.
    pub fn contains_tag(&self, tag_key: &str) -> bool {
        self.by_tag.contains_key(tag_key)
    }

    pub fn tag_keys(&self) -> impl Iterator<Item = &str> {
        self.by_tag.keys().map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.by_tag.len()
    }
}

#[derive(Debug)]
pub(crate) struct FolderRootInfo {
    pub(crate) scan_root: PathBuf,
    pub(crate) label: String,
    pub(crate) game: Option<GameId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EkFolderAlias {
    pub(crate) folder_name: String,
    /// Parsed when the settings load; an alias naming a game this build does
    /// not know is kept aside to write back, never here.
    pub(crate) game: GameId,
}

#[derive(Default)]
/// Root of a browser tree whose entry indices address the owning entry vector.
/// Reusing a tree with a different entry vector is invalid even when paths look
/// identical, because nodes store positional indices rather than tag keys.
pub struct TagTree {
    pub children: Vec<TagTreeNode>,
    pub entries: Vec<usize>,
}

#[derive(Default)]
/// One lazily populated folder or group node in a [`TagTree`].
/// The `*_loaded` flags distinguish an unexpanded node from a known-empty node.
pub struct TagTreeNode {
    pub label: String,
    pub rel_path: PathBuf,
    pub children: Vec<TagTreeNode>,
    pub children_loaded: bool,
    pub entries: Vec<usize>,
    pub entries_loaded: bool,
    /// Seeded from the workspace's pending-folder set rather than derived from
    /// any entry's `display_path`. A pending node that is also childless and
    /// entryless is one nothing has landed in yet, and is the only kind the
    /// browser offers to delete.
    pub pending: bool,
}

#[derive(Default)]
struct TreeBuildNode {
    entries: Vec<usize>,
    children: BTreeMap<String, TreeBuildNode>,
    pending: bool,
}

pub mod ce_audio;
mod editing_kit;
mod index;
mod loading;
mod tree;
pub(crate) mod reads;
pub(crate) mod store;
pub(crate) mod watch;
#[cfg(test)]
mod test_support;

pub(crate) use editing_kit::*;
#[cfg(test)]
use index::open_index_db;
pub(crate) use index::*;
pub use loading::*;
pub use tree::*;
use tree::{
    display_path_with_friendly_extension, display_str_with_friendly_extension, path_to_display,
};

#[cfg(test)]
mod tests {
    use super::*;


    /// One name, one allocation: equal names share it, the text is kept
    /// exactly (case and punctuation included), and different names do not
    /// collapse into one.
    #[test]
    fn group_names_are_interned_by_exact_text() {
        let first = intern_group_name("render_model");
        let again = intern_group_name(&String::from("render_model"));
        assert!(Arc::ptr_eq(&first, &again));
        assert_eq!(&*first, "render_model");
        let other_case = intern_group_name("Render_Model");
        assert!(!Arc::ptr_eq(&first, &other_case));
        assert_eq!(&*other_case, "Render_Model");
        assert!(!Arc::ptr_eq(&first, &intern_group_name("model")));
    }

    /// An indexed name is the shared copy, and a group the index does not
    /// name has none.
    #[test]
    fn an_indexed_group_name_is_the_shared_copy() {
        let names =
            TagNameIndex::from_meta_json(&serde_json::json!({ "tag_index": { "bipd": "biped" } })).unwrap();
        let indexed = indexed_group_name(&names, u32::from_be_bytes(*b"bipd")).unwrap();
        assert_eq!(&*indexed, "biped");
        assert!(Arc::ptr_eq(&indexed, &intern_group_name("biped")));
        assert_eq!(indexed_group_name(&names, u32::from_be_bytes(*b"zzz?")), None);
    }

    /// A tag placed before the source's scan completes goes into the loaded
    /// list only; one placed after goes into both, and a re-placed tag
    /// replaces its entry in each list rather than adding a second.
    #[test]
    fn a_placed_entry_reaches_the_full_list_only_once_it_is_scanned() {
        let named = |key: &str, name: &str| {
            crate::core::test_kits::loose_entry(key, key, u32::from_be_bytes(*b"bipd"), Some(name))
        };
        let mut loaded = source(Vec::new(), Vec::new());
        loaded.place_entry(named("a", "biped"));
        assert_eq!(loaded.entries.len(), 1);
        assert!(loaded.all_entries.is_empty(), "no scan yet: the scan will find it");

        loaded.complete_scan = true;
        loaded.place_entry(named("b", "biped"));
        loaded.place_entry(named("b", "weapon"));
        let keys = |entries: &[TagEntry]| -> Vec<(String, Option<String>)> {
            entries
                .iter()
                .map(|entry| (entry.key.clone(), entry.group_name.as_deref().map(str::to_owned)))
                .collect()
        };
        assert_eq!(
            keys(&loaded.entries),
            [("a".to_owned(), Some("biped".to_owned())), ("b".to_owned(), Some("weapon".to_owned()))]
        );
        assert_eq!(keys(&loaded.all_entries), [("b".to_owned(), Some("weapon".to_owned()))]);
    }

    /// Campaign Evolved's cook puts a level's generated tags under
    /// `_Generated_`, but the references baked into the tag data still use the
    /// pre-cook path — `c10.scenario` points at `levels\halo1\solo\c10\level_a`
    /// while the payload mounts at `...\c10\_generated_\level_a`. Without the
    /// fallback, exporting a CE scenario's geometry resolved none of its \\Ps.
    #[test]
    fn container_lookup_falls_back_through_generated_folder() {
        let sbsp = u32::from_be_bytes(*b"sbsp");
        let mut index = ContainerTagIndex::default();
        index.insert(
            container_ref_key(sbsp, "levels\\halo1\\solo\\c10\\_generated_\\level_a"),
            3,
            "Meteorite/Content/Tags/Levels/Halo1/Solo/C10/_Generated_/level_a-scenario_structure_bsp.ubulk"
                .to_owned(),
        );

        // The reference as the scenario stores it: backslashes, no `_Generated_`.
        let (container, rel) = index
            .lookup(sbsp, "levels\\halo1\\solo\\c10\\level_a")
            .expect("reference should resolve through the _Generated_ folder");
        assert_eq!(container, 3);
        assert!(rel.ends_with("level_a-scenario_structure_bsp.ubulk"));

        // The literal mounted path still resolves.
        assert!(
            index
                .lookup(sbsp, "levels\\halo1\\solo\\c10\\_generated_\\level_a")
                .is_some()
        );
        // Wrong group and unknown paths still miss.
        assert!(
            index
                .lookup(
                    u32::from_be_bytes(*b"scnr"),
                    "levels\\halo1\\solo\\c10\\level_a"
                )
                .is_none()
        );
        assert!(
            index
                .lookup(sbsp, "levels\\halo1\\solo\\c99\\nope")
                .is_none()
        );
    }

    /// An exact hit must never be shadowed by a `_Generated_` neighbour.
    #[test]
    fn exact_container_match_wins_over_generated_fallback() {
        let sbsp = u32::from_be_bytes(*b"sbsp");
        let mut index = ContainerTagIndex::default();
        index.insert(
            container_ref_key(sbsp, "levels\\x\\bsp"),
            1,
            "exact.ubulk".to_owned(),
        );
        index.insert(
            container_ref_key(sbsp, "levels\\x\\_generated_\\bsp"),
            2,
            "generated.ubulk".to_owned(),
        );
        assert_eq!(
            index.lookup(sbsp, "levels\\x\\bsp"),
            Some((1, "exact.ubulk"))
        );
    }

    fn entry(key: &str) -> TagEntry {
        crate::core::test_kits::loose_entry(key, key, 0, None)
    }

    fn source(entries: Vec<TagEntry>, all_entries: Vec<TagEntry>) -> LoadedSourceData {
        LoadedSourceData {
            label: "test".to_owned(),
            entries: entries.into(),
            all_entries: all_entries.into(),
            complete_scan: false,
            ..LoadedSourceData::for_test(
                TagSource::SingleFile {
                    path: PathBuf::from("a"),
                },
                Vec::new(),
            )
        }
    }

    fn found<'a>(source: &'a LoadedSourceData, key: &str) -> Option<&'a str> {
        source
            .entry_for_key(key)
            .map(|entry| entry.display_path.as_str())
    }

    /// The lists are mutated in many places behind the hints' back. Whatever
    /// happens to them, a lookup answers exactly what a scan would.
    #[test]
    fn key_lookups_stay_right_as_the_lists_change_under_them() {
        let mut source = source(vec![entry("a"), entry("b")], vec![entry("c")]);
        assert_eq!(found(&source, "b"), Some("b"));
        assert_eq!(found(&source, "c"), Some("c"), "found in the full scan");
        assert_eq!(found(&source, "b"), Some("b"), "and again from the hint");

        // Inserting ahead of a remembered key moves it: the stale hint is
        // caught, not trusted.
        source.entries.insert(0, entry("z"));
        assert_eq!(found(&source, "b"), Some("b"));

        // The browser's lazy loader appends; a key nobody asked about before
        // is found by the fallback.
        source.entries.push(entry("d"));
        assert_eq!(found(&source, "d"), Some("d"));

        // A removed key is gone, even though its hint pointed at a real slot.
        source.entries.retain(|entry| entry.key != "b");
        assert_eq!(found(&source, "b"), None);
        source.all_entries.clear();
        assert_eq!(found(&source, "c"), None);
        assert_eq!(found(&source, "missing"), None);
    }

    /// The lists are shared with snapshots rather than copied into them, and
    /// a write copies them only then: a snapshot taken before an upsert keeps
    /// the lists as they were, as it did when it was a copy, and the source
    /// sees the upsert.
    #[test]
    fn a_snapshot_taken_before_an_upsert_does_not_see_it() {
        let mut source = source(vec![entry("a"), entry("c")], vec![entry("a"), entry("c")]);
        let lazy = source.entries.shared();
        let all = source.all_entries.shared();
        let full = source.shared_full_entry_set();
        assert!(Arc::ptr_eq(&all, &full), "a snapshot shares the list, not a copy of it");

        source.upsert_entry(entry("b"), &[]);

        let keys = |list: &[TagEntry]| list.iter().map(|entry| entry.key.clone()).collect::<Vec<_>>();
        assert_eq!(keys(&lazy), ["a", "c"]);
        assert_eq!(keys(&all), ["a", "c"]);
        assert_eq!(keys(&full), ["a", "c"]);
        assert_eq!(keys(&source.entries), ["a", "b", "c"]);
        assert_eq!(keys(&source.all_entries), ["a", "b", "c"]);
        assert!(!Arc::ptr_eq(&all, &source.all_entries.shared()));
    }

    /// A key found once is found again without scanning, which is the point.
    #[test]
    fn a_repeated_key_lookup_does_not_scan_again() {
        let entries: Vec<TagEntry> = (0..1000).map(|index| entry(&format!("k{index}"))).collect();
        let source = source(entries, Vec::new());
        assert_eq!(found(&source, "k999"), Some("k999"));
        let before = KEY_SCANS.with(std::cell::Cell::get);
        for _ in 0..100 {
            assert_eq!(found(&source, "k999"), Some("k999"));
        }
        assert_eq!(KEY_SCANS.with(std::cell::Cell::get), before);
    }

    /// Packages layer as tags do: the last-mounted container is read, and
    /// removing one container's copy leaves the others.
    #[test]
    fn a_mods_package_overrides_the_games_until_it_is_deleted() {
        const PACKAGE: &str = "/game/tags/sound/x-sound";
        let mut packages = ContainerPackageIndex::default();
        packages.insert(PACKAGE.to_owned(), 0, "Game/x-sound.uasset".to_owned());
        packages.insert(PACKAGE.to_owned(), 5, "Mod/x-sound.uasset".to_owned());
        assert_eq!(
            packages.lookup("/Game/Tags/Sound/X-Sound"),
            Some((5, "Mod/x-sound.uasset"))
        );

        // A rename inside the game's container rewrites its copy, beneath the
        // mod's.
        packages.insert(PACKAGE.to_owned(), 0, "Game/renamed.uasset".to_owned());
        assert_eq!(packages.lookup(PACKAGE), Some((5, "Mod/x-sound.uasset")));

        assert!(packages.remove(PACKAGE, 5), "the mod's copy is deleted");
        assert_eq!(packages.lookup(PACKAGE), Some((0, "Game/renamed.uasset")));
        assert!(!packages.remove(PACKAGE, 5));
        assert!(packages.remove(PACKAGE, 0));
        assert_eq!(packages.lookup(PACKAGE), None);
        assert!(packages.is_empty());
    }

    #[test]
    fn a_kits_root_and_data_sit_beside_its_tags_folder() {
        let layout = KitLayout::from_tags_folder(Path::new("/ek/tags")).unwrap();
        assert_eq!(layout.root, PathBuf::from("/ek"));
        assert_eq!(layout.tags, PathBuf::from("/ek/tags"));
        assert_eq!(layout.data, PathBuf::from("/ek/data"));
        assert!(layout.tags_is_root_tags_folder());
    }

    /// A folder of loose tags with another name still has its parent for a
    /// root, the same as the terminal and sound extraction always used; the
    /// tools can't see it, so scenario launching refuses it.
    #[test]
    fn a_tags_folder_with_another_name_is_not_the_tools_folder() {
        let layout = KitLayout::from_tags_folder(Path::new("/ek/tags_moda")).unwrap();
        assert_eq!(layout.root, PathBuf::from("/ek"));
        assert_eq!(layout.data, PathBuf::from("/ek/data"));
        assert!(!layout.tags_is_root_tags_folder());
        assert!(KitLayout::from_tags_folder(Path::new("/")).is_none());
    }

    #[test]
    fn non_default_languages_use_the_data_folders_language_sibling() {
        let layout = KitLayout::from_tags_folder(Path::new("/ek/tags")).unwrap();
        assert_eq!(layout.data_for_language(None), PathBuf::from("/ek/data"));
        assert_eq!(
            layout.data_for_language(Some("french")),
            PathBuf::from("/ek/data_french")
        );
    }

    #[test]
    fn only_a_loose_folder_has_a_kit_layout() {
        let loose = TagSource::LooseFolder {
            root: PathBuf::from("/ek/tags"),
            game: None,
            definitions_root: PathBuf::new(),
        };
        let single = TagSource::SingleFile {
            path: PathBuf::from("/ek/tags/a.weapon"),
        };
        let with = |source| LoadedSourceData {
            label: String::new(),
            complete_scan: false,
            ..LoadedSourceData::for_test(source, Vec::new())
        };
        assert_eq!(
            with(loose).kit_layout().map(|layout| layout.root),
            Some(PathBuf::from("/ek"))
        );
        assert_eq!(with(single).kit_layout(), None);
    }
}
