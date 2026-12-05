//! Finding a character's meshes: the mesh-sync and path indexes over the game's packages.

use super::super::spawn_background;
use super::MountedContainer;
use super::export::{CEV_CV, CEV_HV};
use blam_tags::iostore::IoStoreArchive;
use blam_tags::iostore::ue_types::FPackageObjectIndex;
use blam_tags::iostore::zen::FZenPackageHeader;
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, LazyLock, Mutex};

/// Heuristic: is this a first-person hand/body model (`spartans_fp`,
/// `.../fp_body`)? Those are `FirstPersonHands`/`FirstPersonBody`
/// representations sourced outside the world mesh-sync path.
///
/// `model_key` is lowercased already and always ends in `<name>-model`, so
/// the first-person marks are looked for in its folders.
pub(super) fn is_first_person_model(model_key: &str) -> bool {
    model_key.contains("_fp/") || model_key.contains("/fp_") || model_key.contains("fp_body")
}

/// Find a character's UE asset root by locating the `*MeshSynchronization`
/// data asset that imports this model's package, returning a
/// `.../characters/<name>` path prefix.
pub(super) fn cev_find_character_root(
    containers: &[MountedContainer],
    model_key: &str,
) -> Option<String> {
    let index = cev_path_index(containers);
    for (norm, container, entry) in &index.mesh_sync {
        // Positions come from a cache keyed by the files' stat: one that no
        // longer fits the mounted archives is skipped, not indexed past.
        let Some(c) = containers.get(*container) else {
            continue;
        };
        let Some(e) = c.archive.entries().get(*entry) else {
            continue;
        };
        let Ok(bytes) = c.archive.read(&e.path) else {
            continue;
        };
        let Ok(hdr) = FZenPackageHeader::deserialize(
            &mut Cursor::new(&bytes[..]),
            None,
            CEV_CV,
            CEV_HV,
            None,
        ) else {
            continue;
        };
        let hit = hdr.imported_package_names.iter().any(|p| {
            p.to_ascii_lowercase()
                .replace('\\', "/")
                .ends_with(model_key)
        });
        if !hit {
            continue;
        }
        // Char folder = the dir holding this DA's `Common/` subfolder
        // (or the DA's own dir when it isn't under a `Common/`).
        return norm
            .rsplit_once("/common/")
            .map(|(root, _)| root.to_string())
            .or_else(|| norm.rsplit_once('/').map(|(root, _)| root.to_string()));
    }
    None
}

/// Native UClass object paths, identified by class (not filename) so resolution
/// is robust to the game's inconsistent asset-naming. A native class shows up in
/// an export's `class_index` as a `ScriptImport` whose value is the CityHash64
/// of the lowercased object path — so we compare against a precomputed
/// `FPackageObjectIndex` in O(1).
const CEV_MESHSYNC_DA_CLASS: &str = "/Script/BlamSynchronization.BlamMeshSynchronizationDataAsset";

const CEV_MESHSYNC_COMP_CLASS: &str =
    "/Script/BlamSynchronization.BlamMeshSynchronizationComponent";

const CEV_MESHSYNC_COMP_BASE_CLASS: &str =
    "/Script/BlamSynchronization.BlamMeshSynchronizationComponentBase";

/// Precomputed class indices `(mesh-sync DA, component, component base)`.
pub(super) static CEV_CLASSES: LazyLock<(
    FPackageObjectIndex,
    FPackageObjectIndex,
    FPackageObjectIndex,
)> = LazyLock::new(|| {
    (
        FPackageObjectIndex::create_script_import(CEV_MESHSYNC_DA_CLASS),
        FPackageObjectIndex::create_script_import(CEV_MESHSYNC_COMP_CLASS),
        FPackageObjectIndex::create_script_import(CEV_MESHSYNC_COMP_BASE_CLASS),
    )
});

/// One actor Blueprint that owns a mesh-sync component (identified by class).
#[derive(Clone)]
pub(super) struct ActorRef {
    pub(super) container: usize,
    pub(super) path: String,
}

/// The mesh-sync binding graph for a mounted container set, built once and
/// cached: which actor Blueprints render which model. Built by a single
/// header-only pass (via [`IoStoreArchive::read_prefix`]) that identifies every
/// `BlamMeshSynchronizationDataAsset` and every actor with a
/// `BlamMeshSynchronizationComponent` **by class**, then joins them through the
/// import graph (actor → imports DA → DA's `ModelTag` is the model). No filename
/// heuristics: the class check catches `DA_*`, `BP_*`, and tokenless device
/// assets alike, and the import join is immune to codename aliases
/// (`tuning_fork`↔`Spirit`, `monitor`↔`GuiltySpark`, …).
pub(super) struct CevMeshSyncIndex {
    /// `(imported model package name, lowercased) → actor Blueprints that render
    /// it`. Matched against a previewed model by suffix, preserving the exact
    /// `ends_with` semantics the resolver has always used.
    pub(super) by_model: Vec<(String, Vec<ActorRef>)>,
}

impl CevMeshSyncIndex {
    /// Every actor rendering a model whose key ends with `model_key`, each
    /// once and in container-then-path order: several keys can match the
    /// suffix, and the index is built from a hash map, so without the sort
    /// which actor comes first would change from run to run.
    pub(super) fn actors_for(&self, model_key: &str) -> Vec<&ActorRef> {
        let mut refs: Vec<&ActorRef> = self
            .by_model
            .iter()
            .filter(|(model, _)| model.ends_with(model_key))
            .flat_map(|(_, actors)| actors.iter())
            .collect();
        refs.sort_by(|a, b| (a.container, &a.path).cmp(&(b.container, &b.path)));
        refs.dedup_by(|a, b| a.container == b.container && a.path == b.path);
        refs
    }
}

/// Cache of the mesh-sync index, one per mounted container set
/// ([`CevSetCache`]). Building it scans every package header once (~5s), so
/// we keep it for the life of the mount rather than rebuilding per preview.
static CEV_INDEX_CACHE: LazyLock<Mutex<CevSetCache<CevMeshSyncIndex>>> =
    LazyLock::new(Default::default);

/// Every `.uasset` in a mounted container set, found by name without a scan.
pub(super) struct CevPathIndex {
    /// Lowercased file name (`sk_foo.uasset`) → `(container, entry)`, in the
    /// order a scan of containers then entries meets them. Containers mount
    /// lowest priority first, so the last match is the one that wins, a
    /// mod's over the game's.
    pub(super) by_file_name: HashMap<String, Vec<(usize, usize)>>,
    /// The mesh-sync assets (lowercased, `/`-separated paths), in scan order.
    pub(super) mesh_sync: Vec<(String, usize, usize)>,
}

/// Cache of [`CevPathIndex`], kept like [`CEV_INDEX_CACHE`].
static CEV_PATH_INDEX_CACHE: LazyLock<Mutex<CevSetCache<CevPathIndex>>> =
    LazyLock::new(Default::default);

/// One value per mounted container set, keyed by the set's `.utoc` paths and
/// stamped with their sizes and modified times ([`cev_container_set_key`]).
///
/// A set whose files changed (a game update, a mod container rewritten by a
/// save) replaces its entry instead of adding one beside it, so an index of
/// files that no longer exist does not stay in memory for the rest of the
/// session.
pub(super) struct CevSetCache<T> {
    entries: HashMap<String, (String, Arc<T>)>,
}

impl<T> Default for CevSetCache<T> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }
}

impl<T> CevSetCache<T> {
    /// The value for `set` if it was built from files stamped `stamp`.
    pub(super) fn get(&self, set: &str, stamp: &str) -> Option<Arc<T>> {
        self.entries
            .get(set)
            .filter(|(held, _)| held == stamp)
            .map(|(_, value)| value.clone())
    }

    /// Keep `value` for `set`, replacing whatever an older stamp built.
    pub(super) fn put(&mut self, set: String, stamp: String, value: Arc<T>) {
        self.entries.insert(set, (stamp, value));
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// The cached value for a container set, built by `build` when there is none
/// for the set's files as they are now. A build that fails caches nothing, so
/// the next ask tries again. The lock is held through the build, so a second
/// ask waits for the first build rather than starting its own.
pub(super) fn cev_cached_for_set<T, E>(
    cache: &Mutex<CevSetCache<T>>,
    containers: &[MountedContainer],
    build: impl FnOnce() -> Result<T, E>,
) -> Result<Arc<T>, E> {
    let set = files_set(containers.iter().map(|c| c.utoc_path.as_path()));
    let stamp = cev_container_set_key(containers);
    // A build that panicked poisons the lock; the map it guards is still sound.
    let mut cache = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(value) = cache.get(&set, &stamp) {
        return Ok(value);
    }
    let value = Arc::new(build()?);
    cache.put(set, stamp, value.clone());
    Ok(value)
}

/// Files by path alone: which set they are, whatever their contents.
fn files_set<'a>(paths: impl Iterator<Item = &'a std::path::Path>) -> String {
    paths
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join("|")
}

/// A container set's identity: its `.utoc` paths, with each one's size and
/// modified time, so a game update that rewrites them makes a new set rather
/// than reusing indices of the old.
pub(super) fn cev_container_set_key(containers: &[MountedContainer]) -> String {
    files_key(containers.iter().map(|c| c.utoc_path.as_path()))
}

/// Files by path, size and modified time.
pub(super) fn files_key<'a>(paths: impl Iterator<Item = &'a std::path::Path>) -> String {
    let stamp = |path: &std::path::Path| {
        let metadata = std::fs::metadata(path).ok();
        let modified = metadata
            .as_ref()
            .and_then(|metadata| metadata.modified().ok());
        let since = modified.and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok());
        (
            metadata.map_or(0, |metadata| metadata.len()),
            since.map_or(0, |since| since.as_nanos()),
        )
    };
    paths
        .map(|path| {
            let (len, modified) = stamp(path);
            format!("{}@{len}@{modified}", path.display())
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn build_ce_path_index(containers: &[MountedContainer]) -> CevPathIndex {
    index_ce_paths(containers.iter().enumerate().flat_map(|(container, c)| {
        c.archive
            .entries()
            .iter()
            .enumerate()
            .map(move |(entry, e)| (container, entry, e.path.as_str()))
    }))
}

/// Index `(container, entry, path)` in the order given.
pub(super) fn index_ce_paths<'p>(
    paths: impl Iterator<Item = (usize, usize, &'p str)>,
) -> CevPathIndex {
    let mut by_file_name: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
    let mut mesh_sync = Vec::new();
    for (container, entry, path) in paths {
        let norm = path.to_ascii_lowercase().replace('\\', "/");
        if !norm.ends_with(".uasset") {
            continue;
        }
        let file_name = norm.rsplit('/').next().unwrap_or(&norm).to_owned();
        by_file_name
            .entry(file_name)
            .or_default()
            .push((container, entry));
        if norm.contains("meshsync") {
            mesh_sync.push((norm, container, entry));
        }
    }
    CevPathIndex {
        by_file_name,
        mesh_sync,
    }
}

/// The cached path index for this container set (built on first use).
pub(super) fn cev_path_index(containers: &[MountedContainer]) -> Arc<CevPathIndex> {
    let built: Result<_, std::convert::Infallible> =
        cev_cached_for_set(&CEV_PATH_INDEX_CACHE, containers, || {
            Ok(build_ce_path_index(containers))
        });
    built.unwrap_or_else(|never| match never {})
}

/// Parse a package's Zen header cheaply — decode only the header prefix (name
/// map + import/export tables live at the front, before the bulky export data),
/// falling back to a full read for the rare header that exceeds the window.
pub(super) fn cev_read_header(archive: &IoStoreArchive, path: &str) -> Option<FZenPackageHeader> {
    if let Ok(bytes) = archive.read_prefix(path, 192 * 1024)
        && let Ok(hdr) =
            FZenPackageHeader::deserialize(&mut Cursor::new(&bytes[..]), None, CEV_CV, CEV_HV, None)
    {
        return Some(hdr);
    }
    let bytes = archive.read(path).ok()?;
    FZenPackageHeader::deserialize(&mut Cursor::new(&bytes[..]), None, CEV_CV, CEV_HV, None).ok()
}

/// The lowercased basename stem (no dir, no extension) of a UE path.
fn cev_stem(path: &str) -> String {
    let n = path.to_ascii_lowercase().replace('\\', "/");
    let base = n.rsplit('/').next().unwrap_or(&n);
    base.strip_suffix(".uasset").unwrap_or(base).to_string()
}

/// Build the mesh-sync binding index for a container set (see [`CevMeshSyncIndex`]).
fn build_ce_mesh_sync_index(containers: &[MountedContainer]) -> CevMeshSyncIndex {
    let (da_class, comp_class, comp_base_class) = *CEV_CLASSES;

    // Single header-only pass over every `.uasset`.
    // `da_to_models`: DA stem → the `-model` package names it imports (its ModelTag).
    // `actors`: actor refs that own a mesh-sync component, with the DA stems they import.
    let mut da_to_models: HashMap<String, Vec<String>> = HashMap::new();
    let mut actors: Vec<(ActorRef, Vec<String>)> = Vec::new();
    for (ci, c) in containers.iter().enumerate() {
        for e in c.archive.entries() {
            if !e.path.to_ascii_lowercase().ends_with(".uasset") {
                continue;
            }
            let Some(hdr) = cev_read_header(&c.archive, &e.path) else {
                continue;
            };
            let is_da = hdr.exports_class(da_class);
            let has_comp = hdr.exports_class(comp_class) || hdr.exports_class(comp_base_class);
            if !is_da && !has_comp {
                continue;
            }
            if is_da {
                let models: Vec<String> = hdr
                    .imported_package_names
                    .iter()
                    .map(|p| p.to_ascii_lowercase().replace('\\', "/"))
                    .filter(|p| p.ends_with("-model"))
                    .collect();
                if !models.is_empty() {
                    da_to_models
                        .entry(cev_stem(&e.path))
                        .or_default()
                        .extend(models);
                }
            }
            if has_comp {
                let imported_stems: Vec<String> = hdr
                    .imported_package_names
                    .iter()
                    .map(|p| cev_stem(p))
                    .collect();
                actors.push((
                    ActorRef {
                        container: ci,
                        path: e.path.clone(),
                    },
                    imported_stems,
                ));
            }
        }
    }

    // Join: an actor renders model M if it imports a DA whose ModelTag is M.
    let mut model_to_actors: HashMap<String, Vec<ActorRef>> = HashMap::new();
    for (actor, imported_stems) in &actors {
        let mut models: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for stem in imported_stems {
            if let Some(m) = da_to_models.get(stem) {
                models.extend(m.iter().cloned());
            }
        }
        for m in models {
            let list = model_to_actors.entry(m).or_default();
            if !list
                .iter()
                .any(|a| a.container == actor.container && a.path == actor.path)
            {
                list.push(actor.clone());
            }
        }
    }

    let by_model: Vec<(String, Vec<ActorRef>)> = model_to_actors.into_iter().collect();
    CevMeshSyncIndex { by_model }
}

/// The cached mesh-sync index for this container set (built on first use).
pub(super) fn cev_mesh_sync_index(containers: &[MountedContainer]) -> Arc<CevMeshSyncIndex> {
    // Held for the whole build, so a preview that asks while the prewarm is
    // running waits for it instead of scanning every header a second time.
    let built: Result<_, std::convert::Infallible> =
        cev_cached_for_set(&CEV_INDEX_CACHE, containers, || {
            Ok(build_ce_mesh_sync_index(containers))
        });
    built.unwrap_or_else(|never| match never {})
}

/// Build a Campaign Evolved container set's mesh-sync index in the background
/// as soon as it is mounted.
///
/// Building it scans every package header in the install, about five
/// seconds. Built here, the first preview finds it ready (or waits on this
/// build rather than starting its own).
pub(in crate::app) fn prewarm_ce_mesh_sync_index(containers: Vec<MountedContainer>) {
    spawn_background("Campaign Evolved mesh index prewarm", move || {
        cev_path_index(&containers);
        cev_mesh_sync_index(&containers);
    });
}
