//! The process's tag tables: the raw tags every reader shares
//! ([`instances`]), the tags open in an editor ([`open_tags`]), and what
//! readers made of tags ([`forms`]), with the one place that puts a loaded
//! source's reader together from them ([`tag_kit`]).
//!
//! What a job reads is decided by the reader it is given, never by the thread
//! it runs on: [`TagKit`] with the open documents, `TagKit::saved_only`
//! without them, a [`TagKit`] on a registry of its own for a page that shows
//! only its own unsaved edits (`Baboon::page_tags`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use blam_sim::tag_files::runtime_tag::RuntimeTags;
use blam_sim::tag_files::TagKit;
#[cfg(test)]
use blam_sim::tag_files::Tags;
use blam_tags::tag_files::TagFileName;
use blam_tags::{OpenTags, TagInstances, TagInstancesPolicy, TagKey, TagStore, format_group_tag};

use super::{TagEntry, TagEntryLocation, TagSource};
#[cfg(test)]
use crate::core::game::GameId;
use crate::core::{tag_key as entry_key, tag_path};

/// The least and the most a table keeps after the last reader let go.
const KEPT_AT_LEAST: u64 = 128 << 20;
const KEPT_AT_MOST: u64 = 512 << 20;

/// How many bytes each table keeps after the last reader let go: a
/// thirty-second of the installed memory, between [`KEPT_AT_LEAST`] and
/// [`KEPT_AT_MOST`], so a second look at a level parses nothing and a small
/// machine keeps room for what is on screen.
fn kept_budget(installed: Option<u64>) -> usize {
    // A machine that does not say is taken for one of 8 GB.
    let bytes = (installed.unwrap_or(8 << 30) / 32).clamp(KEPT_AT_LEAST, KEPT_AT_MOST);
    usize::try_from(bytes).unwrap_or(usize::MAX)
}

/// The machine's installed memory in bytes, asked once. `None` when the
/// system does not say.
pub(crate) fn installed_memory() -> Option<u64> {
    static INSTALLED: OnceLock<Option<u64>> = OnceLock::new();
    *INSTALLED.get_or_init(ask_installed_memory)
}

#[cfg(target_os = "macos")]
fn ask_installed_memory() -> Option<u64> {
    let out = std::process::Command::new("sysctl").args(["-n", "hw.memsize"]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

#[cfg(target_os = "linux")]
fn ask_installed_memory() -> Option<u64> {
    memory_of_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

/// `MemTotal:       16318480 kB`, in bytes.
#[cfg(any(target_os = "linux", test))]
fn memory_of_meminfo(text: &str) -> Option<u64> {
    let total = text.lines().find_map(|line| line.strip_prefix("MemTotal:"))?;
    let kilobytes: u64 = total.split_whitespace().next()?.parse().ok()?;
    kilobytes.checked_mul(1024)
}

#[cfg(target_os = "windows")]
fn ask_installed_memory() -> Option<u64> {
    use ::windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: `status` is a live, writable structure that states its own
    // size, which is all the call asks for.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some(status.ullTotalPhys)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn ask_installed_memory() -> Option<u64> {
    None
}

/// The process's one table of raw tags.
pub(crate) fn instances() -> &'static TagInstances {
    static INSTANCES: OnceLock<TagInstances> = OnceLock::new();
    INSTANCES.get_or_init(|| TagInstances::new(TagInstancesPolicy { kept_bytes: kept_budget(installed_memory()) }))
}

/// The tags open in an editor, at the state their documents have now. Written
/// only by `app::documents::{commit, changes}`.
pub(crate) fn open_tags() -> &'static OpenTags {
    static OPEN: OnceLock<OpenTags> = OnceLock::new();
    OPEN.get_or_init(OpenTags::default)
}

/// The process's one table of what readers made of tags. Its entries are
/// filed by kit, so kits share it.
pub(crate) fn forms() -> &'static RuntimeTags {
    static FORMS: OnceLock<RuntimeTags> = OnceLock::new();
    FORMS.get_or_init(|| RuntimeTags::new(kept_budget(installed_memory())))
}

/// Called on a worker once the last preview has remained closed. Keep a
/// small hot set for ordinary tag editing. This only releases budget-owned
/// references; open documents, active jobs and borrowed forms stay valid.
pub(crate) fn trim_idle_preview_data() {
    let active = kept_budget(installed_memory());
    forms().trim((active / 16).min(16 << 20));
    instances().trim((active / 8).min(32 << 20));
}

/// `source`'s reader on the process's tables and the open documents. Made
/// once per loaded source and kept in
/// [`LoadedSourceData::tags`](super::LoadedSourceData::tags).
pub(crate) fn tag_kit(source: &TagSource, definitions_root: &Path) -> TagKit {
    TagKit::new(
        TagStore::new(Arc::new(source.clone()), instances().clone(), open_tags().clone()),
        Arc::from(definitions_root),
        forms().clone(),
    )
}

/// What the tag at `entry` is called in the store, spelled as the entry
/// spells it: some disks tell letter case apart. Whatever the entry's
/// location, a tag that exists only in memory included.
pub(crate) fn tag_file_name(source: &TagSource, entry: &TagEntry) -> TagFileName {
    entry_name(source.root_path(), entry)
}

/// The key everything outside the browser knows the tag at `entry` by.
pub(crate) fn tag_key(tags: &TagKit, entry: &TagEntry) -> TagKey {
    let store = tags.store();
    TagKey::of(store.id(), &entry_name(store.backend().root_directory_path(), entry))
}

/// [`tag_file_name`] in a source rooted at `root`.
fn entry_name(root: &Path, entry: &TagEntry) -> TagFileName {
    let group_name = || match entry.group_name.as_deref() {
        Some(name) => name.to_owned(),
        None => blam_tags::paths::group_tag_to_extension(entry.group_tag)
            .map_or_else(|| format_group_tag(entry.group_tag).trim_end().to_owned(), str::to_owned),
    };
    match &entry.location {
        TagEntryLocation::LooseFile(path) => {
            let relative = path_in_tags(root, path);
            if let Some(group) = entry.group_name.as_deref()
                && let Some(name) = crate::core::group_folders::name_in_group_folder(&tag_path::relative_tag_path(&relative), group)
            {
                return TagFileName::new(entry.group_tag, group, name);
            }
            // The file's own extension, so that name and extension together
            // spell the file again, whatever its group is called.
            let extension = relative.extension().and_then(|extension| extension.to_str()).map_or_else(group_name, str::to_owned);
            TagFileName::new(entry.group_tag, extension, tag_path::relative_tag_path(&relative.with_extension("")))
        }
        TagEntryLocation::Monolithic { name, group_tag } => TagFileName::new(*group_tag, group_name(), name.as_str()),
        // The display path is the tag path with the group's extension added.
        TagEntryLocation::Container { .. } | TagEntryLocation::NewContainer { .. } => {
            TagFileName::new(entry.group_tag, group_name(), tag_path::without_extension(&entry.display_path))
        }
    }
}

/// `path` from the folder its source's tag paths start at.
fn path_in_tags(root: &Path, path: &Path) -> PathBuf {
    // A source of one file is rooted at the file itself. Its references, and
    // so its own name, start at the `tags` folder above it, else beside it.
    if root == path {
        return blam_tags::paths::derive_tags_root(path)
            .and_then(|tags| entry_key::path_relative_to(&entry_key::without_verbatim_prefix(&path.canonicalize().ok()?), &tags))
            .or_else(|| path.file_name().map(PathBuf::from))
            .unwrap_or_else(|| path.to_path_buf());
    }
    path.strip_prefix(root)
        .map(Path::to_path_buf)
        .ok()
        .or_else(|| entry_key::path_relative_to(path, root))
        .unwrap_or_else(|| path.to_path_buf())
}

/// Tags changed outside their documents (a write on disk, an import, a move):
/// the next question for one asks its file again. `paths` are the changed
/// tags' files as far as the caller knows them.
pub(crate) fn note_batch(tags: &TagKit, changed: &[TagKey], paths: &[&Path]) {
    let backend = tags.store().backend();
    instances().mark_changed(backend.as_ref(), paths);
    let named = || changed.iter().filter(|key| key.group != TagKey::KIT_FILE);
    if paths.len() >= named().count() {
        return;
    }
    // Some file went unnamed: a tag the browser does not list yet. Its key
    // spells it, in lower case, which is how the table compares.
    let reader = tags.tags();
    let spelled: Vec<PathBuf> = named()
        .filter_map(|key| {
            let group_name = reader.group_name(key.group)?;
            backend.tag_file_path(&TagFileName::new(key.group, &*group_name, key.name.as_str()))
        })
        .collect();
    let spelled: Vec<&Path> = spelled.iter().map(PathBuf::as_path).collect();
    instances().mark_changed(backend.as_ref(), &spelled);
}

/// One test job on the tags of `source` as they are saved. `game` is supplied
/// for a loose folder that does not know its own; other sources answer for themselves.
#[cfg(test)]
pub(crate) fn source_tags(source: TagSource, game: GameId, definitions_root: &Path) -> Tags {
    let source = match source {
        TagSource::LooseFolder { root, game: None, definitions_root } => {
            TagSource::LooseFolder { root, game: Some(game), definitions_root }
        }
        source => source,
    };
    tag_kit(&source, definitions_root).saved_only().tags()
}

/// [`source_tags`] for a loose kit's tags folder.
#[cfg(test)]
pub(crate) fn loose_tags(tags_root: impl Into<PathBuf>, game: GameId, definitions_root: &Path) -> Tags {
    let source =
        TagSource::LooseFolder { root: tags_root.into(), game: Some(game), definitions_root: definitions_root.to_path_buf() };
    source_tags(source, game, definitions_root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::source::{NewContainerTemplate, read_entry, read_entry_handle, read_entry_shared};
    use crate::core::test_kits::{TempDirGuard, guarded_temp_dir, loose_entry};
    use blam_tags::{OpenTag, TagFile, TagLoadError, TagVersion};

    const MODEL: u32 = u32::from_be_bytes(*b"hlmt");

    /// A Halo 3 `.model` fresh from its definition, its header's version set
    /// to `version` so that two of them are two contents.
    fn model(version: u32) -> TagFile {
        let mut tag = TagFile::new(crate::core::test_kits::test_definition_path("halo3_mcc/model.json")).expect("a tag");
        tag.header.group_version = version;
        tag
    }

    /// A tags folder holding `objects\crate.model`, its source and the entry.
    fn kit(name: &str) -> (TempDirGuard, TagSource, TagEntry, PathBuf) {
        let root = guarded_temp_dir(name);
        let file = root.join("objects").join("crate.model");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        model(1).write_atomic(&file).unwrap();
        let source = TagSource::LooseFolder {
            root: root.path().to_path_buf(),
            game: Some(GameId::Halo3),
            definitions_root: crate::core::bundled::locate_definitions_root(),
        };
        let mut entry = loose_entry(&entry_key::file_entry_key(&file), "objects\\crate.model", MODEL, Some("model"));
        entry.location = TagEntryLocation::LooseFile(file.clone());
        (root, source, entry, file)
    }

    /// `tag` over the file, at a time of its own however coarse the disk's
    /// clock is.
    fn overwrite(file: &Path, tag: &TagFile, later: u64) {
        tag.write_atomic(file).unwrap();
        let time = std::time::SystemTime::now() + std::time::Duration::from_secs(later);
        std::fs::File::options().write(true).open(file).unwrap().set_modified(time).unwrap();
    }

    #[test]
    fn the_budget_follows_the_installed_memory_between_its_bounds() {
        assert_eq!(kept_budget(Some(2 << 30)), 128 << 20);
        assert_eq!(kept_budget(Some(8 << 30)), 256 << 20);
        assert_eq!(kept_budget(Some(64 << 30)), 512 << 20);
        assert_eq!(kept_budget(None), 256 << 20);
        assert_eq!(memory_of_meminfo("MemTotal:       16318480 kB\nMemFree: 1 kB\n"), Some(16_318_480 * 1024));
        assert_eq!(memory_of_meminfo("MemFree: 1 kB\n"), None);
    }

    /// Two readers of an unchanged file have one tag; a file that changed is
    /// read again, and one that was missing is found once it is there.
    #[test]
    fn a_changed_file_is_read_again() {
        let (_root, source, entry, file) = kit("tag-store-changed");
        let first = read_entry_shared(&source, &entry).expect("reads");
        let again = read_entry_shared(&source, &entry).expect("reads");
        assert!(Arc::ptr_eq(&first, &again), "unchanged: one tag for both");

        overwrite(&file, &model(2), 5);
        instances().mark_changed(&source, &[file.as_path()]);
        let changed = read_entry_shared(&source, &entry).expect("reads");
        assert_eq!((first.header.group_version, changed.header.group_version), (1, 2));

        std::fs::remove_file(&file).unwrap();
        instances().mark_changed(&source, &[file.as_path()]);
        assert!(read_entry_shared(&source, &entry).is_err());
        overwrite(&file, &model(3), 10);
        instances().mark_changed(&source, &[file.as_path()]);
        assert_eq!(read_entry_shared(&source, &entry).expect("reads").header.group_version, 3);
    }

    /// Changing a reader's own copy changes nothing that others share.
    #[test]
    fn an_own_copy_is_a_copy() {
        let (_root, source, entry, _file) = kit("tag-store-own");
        let shared = read_entry_shared(&source, &entry).expect("reads");
        let mut own = read_entry(&source, &entry).expect("reads");
        assert_eq!(own.write_to_bytes().unwrap(), shared.write_to_bytes().unwrap());
        own.header.group_version += 1;
        let again = read_entry_shared(&source, &entry).expect("reads");
        assert!(Arc::ptr_eq(&shared, &again));
        assert_ne!(again.header.group_version, own.header.group_version);
    }

    /// A reader with the open documents is given the document, one of saved
    /// tags the file, and both know which version they have.
    #[test]
    fn an_open_document_is_read_in_place_of_its_file() {
        let (_root, source, entry, _file) = kit("tag-store-open");
        let definitions = crate::core::bundled::locate_definitions_root();
        let open = OpenTags::default();
        let tags = TagKit::new(
            TagStore::new(Arc::new(source.clone()), instances().clone(), open.clone()),
            Arc::from(definitions.as_path()),
            forms().clone(),
        );
        let key = tag_key(&tags, &entry);
        assert_eq!(key, read_entry_handle(&source, &entry).expect("reads").key, "a reader and a document agree on the key");
        let version = TagVersion::Document { id: u64::MAX, revision: 1 };
        open.set(key.clone(), OpenTag { tag: Arc::new(model(9)), version: version.clone() });

        let edited = tags.tags().raw(&key).expect("reads");
        assert_eq!(edited.header.group_version, 9);
        assert!(edited.version.same(&version));
        assert_eq!(tags.saved_only().tags().raw(&key).expect("reads").header.group_version, 1);
        open.remove(&key);
        assert_eq!(tags.tags().raw(&key).expect("reads").header.group_version, 1);
    }

    /// Reads and misses alike are in the job's list, by the entry's key.
    #[test]
    fn a_loose_kits_tag_reads_and_a_missing_one_does_not() {
        let (root, source, entry, _file) = kit("tag-store-loose");
        let definitions = crate::core::bundled::locate_definitions_root();
        let tags = loose_tags(root.path(), GameId::Halo3, &definitions);
        assert_eq!(tags.raw((b"hlmt", "Objects/Crate")).expect("reads").header.group_tag, MODEL);
        assert!(matches!(tags.raw((b"hlmt", "objects\\no_such_crate")), Err(TagLoadError::NotFound { .. })));
        let read = tags.finish();
        assert_eq!(read.len(), 2);
        assert!(read.get(&tag_key(&tag_kit(&source, &definitions), &entry)).is_some());
    }

    /// Every kind of entry has a name in the store: a file by its path under
    /// the tags folder, letters as spelled and only its last extension gone,
    /// a cache's tag by the cache's name, a container's by its tag path.
    #[test]
    fn an_entry_is_named_by_where_its_tag_is() {
        let root = PathBuf::from("/kit/tags");
        let loose = TagSource::LooseFolder { root: root.clone(), game: None, definitions_root: PathBuf::new() };
        let mut entry = loose_entry("k", "shown", MODEL, Some("model"));
        entry.location = TagEntryLocation::LooseFile(root.join("Objects").join("Stripe_1.bitmap.decal_system"));
        let name = tag_file_name(&loose, &entry);
        assert_eq!((name.name.as_str(), name.group_name.as_str()), ("Objects\\Stripe_1.bitmap", "decal_system"));

        entry.location = TagEntryLocation::Monolithic { name: "objects\\crate".to_owned(), group_tag: MODEL };
        assert_eq!(tag_file_name(&loose, &entry), TagFileName::new(MODEL, "model", "objects\\crate"));

        entry.display_path = "objects\\new crate.model".to_owned();
        entry.location = TagEntryLocation::NewContainer {
            template: NewContainerTemplate::Derived { group: "model".to_owned() },
            package: "/Game/Tags/objects/new_crate-model".to_owned(),
            group_tag: MODEL,
        };
        assert_eq!(tag_file_name(&loose, &entry), TagFileName::new(MODEL, "model", "objects\\new crate"));
    }
}
