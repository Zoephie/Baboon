//! Where tests find real editing kits and game installs.
//!
//! Always an environment variable, never a path on one developer's machine.
//! When a variable is unset the path is a placeholder that does not exist, so
//! a test's own "skip unless present" check skips it, and its skip message
//! names the variable to set.

use std::path::{Path, PathBuf};

use crate::core::game::GameId;

fn root(var: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("<set {var}>")))
}

/// The environment variable naming `game`'s editing-kit `tags` folder, or
/// `None` for a game without a standalone editing kit (Campaign Evolved's
/// tags come from its install, [`ce_install`]; Halo 5 has none).
pub(crate) fn kit_var(game: GameId) -> Option<&'static str> {
    match game {
        GameId::HaloCe => Some("BLAM_TEST_HCEEK"),
        GameId::Halo2 => Some("BLAM_TEST_H2EK"),
        GameId::Halo2Amp => Some("BLAM_TEST_H2AEK"),
        GameId::Halo3 => Some("BLAM_TEST_H3EK"),
        GameId::Halo3Odst => Some("BLAM_TEST_ODSTEK"),
        GameId::HaloReach => Some("BLAM_TEST_HREK"),
        GameId::Halo4 => Some("BLAM_TEST_H4EK"),
        GameId::HaloCeSpeartest => Some("BLAM_TEST_SPEARTEST"),
        GameId::CampaignEvolved | GameId::Halo5 => None,
    }
}

/// `game`'s editing-kit `tags` folder, or a placeholder that does not exist
/// when its variable is unset or the game has no editing kit.
pub(crate) fn kit_tags(game: GameId) -> PathBuf {
    match kit_var(game) {
        Some(var) => root(var),
        None => PathBuf::from(format!("<no editing kit for {}>", game.as_str())),
    }
}

/// A kit-gated test's skip when `path` is missing: panics when `var` is set,
/// because a missing file under a kit (or install) that is there means the
/// test's path resolution broke, and a skip would make the test vacuous.
pub(crate) fn skip_missing(var: &str, path: &Path) {
    assert!(
        std::env::var_os(var).is_none(),
        "{var} is set but {} is missing",
        path.display()
    );
    eprintln!("skip: {} missing (set {var})", path.display());
}

/// [`skip_missing`] for a path under the editing kit of the game with id
/// `game` (`halo3_mcc`).
pub(crate) fn skip_missing_kit_file(game: &str, path: &Path) {
    match GameId::from_id(game).and_then(kit_var) {
        Some(var) => skip_missing(var, path),
        None => eprintln!("skip {game}: {} missing (no editing kit)", path.display()),
    }
}

/// A Halo: Combat Evolved (MCC) editing kit's `tags` folder.
pub(crate) fn hceek_tags() -> PathBuf {
    kit_tags(GameId::HaloCe)
}

/// A Halo 2 (MCC) editing kit's `tags` folder.
pub(crate) fn h2ek_tags() -> PathBuf {
    kit_tags(GameId::Halo2)
}

/// A Halo 3 (MCC) editing kit's `tags` folder.
pub(crate) fn h3ek_tags() -> PathBuf {
    kit_tags(GameId::Halo3)
}

/// A Halo Reach (MCC) editing kit's `tags` folder.
pub(crate) fn hrek_tags() -> PathBuf {
    kit_tags(GameId::HaloReach)
}

/// A Halo: Campaign Evolved install (the folder holding `Meteorite`).
pub(crate) fn ce_install() -> PathBuf {
    root("BLAM_TEST_CE")
}

/// A Campaign Evolved install's `Paks` folder.
pub(crate) fn ce_paks() -> PathBuf {
    ce_install().join("Meteorite/Content/Paks")
}

/// The Campaign Evolved `Paks` folder the container tests run against:
/// `BABOON_CE_PAKS`, else [`ce_paks`]. `None`, saying so, when it isn't
/// there, so the test skips.
///
/// The override makes the fixtures runnable wherever the game happens to be
/// installed. Without it a machine with a perfectly good install still skips
/// every container test, and a skip reads exactly like a pass.
pub(crate) fn ce_paks_present() -> Option<PathBuf> {
    let path = std::env::var_os("BABOON_CE_PAKS").map(PathBuf::from).unwrap_or_else(ce_paks);
    if !path.exists() {
        eprintln!("skipping: Campaign Evolved not present at {}", path.display());
        return None;
    }
    Some(path)
}

/// The `Paks` folder the ignored Campaign Evolved audio tests run against:
/// `BLAM_TEST_CE_PAKS`. `None`, saying so, when it is unset or not there,
/// so the test skips.
pub(crate) fn ce_paks_var() -> Option<PathBuf> {
    let Some(root) = std::env::var_os("BLAM_TEST_CE_PAKS").map(PathBuf::from) else {
        eprintln!("skip: BLAM_TEST_CE_PAKS not set");
        return None;
    };
    if !root.exists() {
        eprintln!("skip: no Campaign Evolved paks at {}", root.display());
        return None;
    }
    Some(root)
}

/// Every container in the `Paks` folder at `root` (bar `global.utoc`, which
/// has no directory index), in name order, with the package index over them:
/// the plain mount the audio tests resolve one lookup against. Nothing here
/// layers shipped against modded, as [`mount_ce_paks`]'s full mount does; a
/// container that fails to open is left out.
pub(crate) fn mount_ce_utocs(
    root: &Path,
) -> (Vec<crate::core::source::MountedContainer>, crate::core::source::ContainerPackageIndex) {
    use crate::core::source::{ContainerPackageIndex, MountedContainer, container_package_name};
    let mut utocs: Vec<PathBuf> = std::fs::read_dir(root)
        .expect("read paks dir")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("utoc")))
        .filter(|path| !path.file_name().is_some_and(|name| name.eq_ignore_ascii_case("global.utoc")))
        .collect();
    utocs.sort();
    let mut containers = Vec::new();
    let mut packages = ContainerPackageIndex::default();
    for utoc in utocs {
        let Ok(archive) = blam_tags::iostore::IoStoreArchive::open(&utoc) else {
            continue;
        };
        let index = containers.len();
        for entry in archive.entries() {
            if let Some(package) = container_package_name(&entry.path) {
                packages.insert(package, index, entry.path.clone());
            }
        }
        containers.push(MountedContainer {
            chunk_label: utoc.file_stem().unwrap().to_string_lossy().into_owned(),
            utoc_path: utoc,
            is_mod: false,
            archive: std::sync::Arc::new(archive),
        });
    }
    (containers, packages)
}

/// The tags folder named by the variable `var` when it is set, else the
/// editing kit's of the game with id `game` (`halo3_mcc`): how the ignored
/// sound checks let one test run against any game's tags.
pub(crate) fn env_or_kit_tags(var: &str, game: &str) -> PathBuf {
    std::env::var_os(var).map_or_else(|| PathBuf::from(tag_path(game, "")), PathBuf::from)
}

/// The install's containers mounted as a tag source, or `None` when there is
/// no install ([`ce_paks_present`]).
pub(crate) fn mount_ce_paks() -> Option<crate::core::source::LoadedSourceData> {
    let paks = ce_paks_present()?;
    let defs = definitions();
    let names = crate::core::format::TagNameIndex::load_from_definitions(defs);
    Some(crate::core::source::load_iostore_container_set(paks, &names, defs).expect("mount container set"))
}

/// A mod container the install mounted, to copy from. Taken from the mount
/// rather than a listing of `Paks`, because mods are installed under
/// `Paks/~mods` (where Export Mod writes by default) and the mount finds them
/// at any depth.
pub(crate) fn mounted_ce_mod(loaded: &crate::core::source::LoadedSourceData) -> Option<PathBuf> {
    let crate::core::source::TagSource::IoStoreContainerSet { containers, .. } = &loaded.source else {
        return None;
    };
    containers.iter().find(|container| container.is_mod).map(|container| container.utoc_path.clone())
}

/// A folder of Halo CE `.scenario` tags for the script round-trip tests,
/// from `BLAM_TEST_CE_SCENARIOS`.
pub(crate) fn ce_scenarios() -> PathBuf {
    root("BLAM_TEST_CE_SCENARIOS")
}

/// Whether tests may write into the Campaign Evolved install, which takes
/// `BLAM_TEST_CE_WRITABLE` as well as the install. A test that writes an
/// override container into `Paks` cleans up after itself, but a killed run
/// leaves it there, changing what the game loads; so writing is opted into.
pub(crate) fn ce_install_writable() -> bool {
    std::env::var_os("BLAM_TEST_CE_WRITABLE").is_some()
}

/// A path into a game's editing-kit `tags` folder, as a `&str` so a test that
/// used to hold a literal keeps its shape. `game` is a game id
/// (`halo3_mcc`), as the callers also use it to find the game's definitions;
/// an id no game has gives a placeholder that does not exist, so the test
/// skips. Leaked; this is test code.
pub(crate) fn tag_path(game: &str, rel: &str) -> &'static str {
    let root = match GameId::from_id(game) {
        Some(game) => kit_tags(game),
        None => PathBuf::from(format!("<no game {game}>")),
    };
    let path = if rel.is_empty() { root } else { root.join(rel) };
    leak(&path)
}

/// This repository's own definitions, which tests read tags against.
pub(crate) fn definitions() -> &'static std::path::Path {
    std::path::Path::new(leak(&crate::core::bundled::locate_definitions_root()))
}

/// A file under the bundled definitions, e.g. `"halo2_mcc/model.json"`.
pub(crate) fn test_definition_path(rel: &str) -> PathBuf {
    crate::core::bundled::locate_definitions_root().join(rel)
}

pub(crate) fn leak(path: &Path) -> &'static str {
    Box::leak(path.display().to_string().into_boxed_str())
}

/// A path under the system temp directory that no other test, in this run or
/// a parallel one, will be handed. Not created.
pub(crate) fn unique_temp_path(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "baboon-{name}-{}-{nanos}-{serial}",
        std::process::id()
    ))
}

/// [`unique_temp_path`], created as an empty directory.
pub(crate) fn unique_temp_dir(name: &str) -> PathBuf {
    let dir = unique_temp_path(name);
    std::fs::create_dir_all(&dir).expect("create a temporary test directory");
    dir
}

/// A temporary directory (or file) removed when the guard drops, so a test
/// that fails an assertion part-way does not leave it behind.
pub(crate) struct TempDirGuard(PathBuf);

impl TempDirGuard {
    /// Guard `path`, a directory or a file, made or not yet: it is removed,
    /// if there, on drop.
    pub(crate) fn adopt(path: PathBuf) -> Self {
        Self(path)
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl std::ops::Deref for TempDirGuard {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for TempDirGuard {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if std::fs::symlink_metadata(&self.0).is_ok_and(|meta| meta.is_dir()) {
            let _ = std::fs::remove_dir_all(&self.0);
        } else {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

/// [`unique_temp_dir`] behind a [`TempDirGuard`].
pub(crate) fn guarded_temp_dir(name: &str) -> TempDirGuard {
    TempDirGuard(unique_temp_dir(name))
}

/// A loose-file [`TagEntry`](crate::core::source::TagEntry) for a test:
/// `key`, shown as `display_path`, its file at the path `key` names.
pub(crate) fn loose_entry(
    key: &str,
    display_path: &str,
    group_tag: u32,
    group_name: Option<&str>,
) -> crate::core::source::TagEntry {
    crate::core::source::TagEntry {
        key: key.to_owned(),
        display_path: display_path.to_owned(),
        group_tag,
        group_name: group_name.map(crate::core::source::intern_group_name),
        location: crate::core::source::TagEntryLocation::LooseFile(PathBuf::from(key)),
    }
}

/// The synthetic saved-format samples in `testdata/compat/samples` (see its
/// README; regenerate with `gen_samples.py`).
pub(crate) fn compat_samples() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/compat/samples")
}

/// One JSON sample from [`compat_samples`], parsed.
pub(crate) fn compat_json(rel: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(compat_samples().join(rel))
        .unwrap_or_else(|error| panic!("{rel}: {error}"));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{rel}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kit_game_has_its_own_variable_and_tag_path_follows_it() {
        let mut seen = std::collections::BTreeSet::new();
        for game in GameId::ALL {
            let Some(var) = kit_var(game) else {
                assert_eq!(game, GameId::CampaignEvolved);
                continue;
            };
            assert!(var.starts_with("BLAM_TEST_"), "{var}");
            assert!(seen.insert(var), "{var} named for two games");
            // A game id string reaches the same folder as the game itself.
            assert_eq!(tag_path(game.as_str(), ""), leak(&kit_tags(game)));
        }
        assert!(!Path::new(tag_path("not_a_game", "")).exists());
    }
}
