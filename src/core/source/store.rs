//! Baboon's tag instance table (TAG-LOAD step 2): the engine's
//! [`TagInstances`] (`blam_tags::tag_files::tag_groups::tag_instances`, the
//! games' instance table), kept by Baboon's budget, with Baboon's open
//! documents as its highest-priority loader and Baboon's read recording as
//! its observer ([`super::reads`]).
//!
//! A load scope is the engine's explicit [`LoadScope`]; Baboon keeps the one a
//! thread reads in as that thread's current scope ([`scope`], [`within`]), so
//! the many readers that read through [`super::read_entry_shared`] need not
//! carry it.

use std::cell::RefCell;
use std::sync::{Arc, OnceLock};

use blam_tags::TagFile;
use blam_tags::tag_files::tag_groups::tag_group_loading_interceptor::LoadTagFlags;
use blam_tags::tag_files::tag_groups::tag_instances::{LoadScope, TagInstances, TagInstancesPolicy};
use blam_tags::tag_files::{TagFileName, TagFilesError};

use super::TagSource;

/// Files at least this large are not kept outside a scope (BSPs, lightmap
/// data, large bitmaps): a parsed one runs to hundreds of megabytes.
pub(crate) const KEPT_FILE_BYTES: u64 = 8 << 20;

/// The parsed bytes the table keeps outside scopes: a quarter of a gigabyte,
/// or less on a machine with little memory (a twentieth of it).
pub(crate) fn kept_budget() -> u64 {
    let memory = installed_memory().unwrap_or(8 << 30);
    (256u64 << 20).min(memory / 20)
}

fn installed_memory() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("sysctl").args(["-n", "hw.memsize"]).output().ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// The priority Baboon's open documents answer at: above every other loader.
const OPEN_DOCUMENTS_PRIORITY: i32 = 100;

/// The process's tag instance table.
pub(crate) fn instances() -> &'static TagInstances {
    static INSTANCES: OnceLock<TagInstances> = OnceLock::new();
    INSTANCES.get_or_init(|| {
        let instances = TagInstances::new(TagInstancesPolicy { kept_file_bytes: KEPT_FILE_BYTES, kept_bytes: kept_budget() });
        instances.register_instance_loader(OPEN_DOCUMENTS_PRIORITY, Arc::new(super::reads::OpenDocuments));
        instances.register_observer(Arc::new(super::reads::ReadRecorder));
        instances
    })
}

#[cfg(test)]
/// Keep tags (on by default). Off, every read parses its file, as before,
/// and what is kept goes (tests compare the two).
pub(crate) fn set_enabled(enabled: bool) {
    instances().set_enabled(enabled);
}

/// What the table has done in this process (tests and measurements).
#[cfg(test)]
pub(crate) fn stats() -> blam_tags::tag_files::tag_groups::tag_instances::TagInstancesStats {
    instances().stats()
}

thread_local! {
    static SCOPE: RefCell<Option<LoadScope>> = const { RefCell::new(None) };
}

/// `work` as one load: each tag file it reads through the table is read and
/// parsed once, pinned until `work` returns, and checked against its file
/// once. A scope inside another is the outer one. Hand [`current`] to other
/// threads working for the same load ([`within`]).
pub(crate) fn scope<R>(work: impl FnOnce() -> R) -> R {
    if let Some(outer) = current() {
        return within(&outer, work);
    }
    let scope = instances().load_scope();
    within(&scope, work)
}

/// The scope this thread reads in, if any.
pub(crate) fn current() -> Option<LoadScope> {
    SCOPE.with(|scope| scope.borrow().clone())
}

/// `work` reading in `scope` (a load's other threads).
pub(crate) fn within<R>(scope: &LoadScope, work: impl FnOnce() -> R) -> R {
    struct Restore(Option<LoadScope>);
    impl Drop for Restore {
        fn drop(&mut self) {
            SCOPE.with(|scope| *scope.borrow_mut() = self.0.take());
        }
    }
    let _restore = Restore(SCOPE.with(|current| current.borrow_mut().replace(scope.clone())));
    work()
}

/// How a reader takes the tag.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Use {
    /// Only looks: shares the kept tag, and a fresh read is kept.
    Share,
    /// Wants its own copy (the caller copies a shared tag): a fresh read is
    /// not kept.
    Own,
}

/// The tag `tag` of `source`, through the table, in this thread's scope.
pub(crate) fn read(source: &TagSource, tag: &TagFileName, how: Use) -> Result<Arc<TagFile>, TagFilesError> {
    let flags = match how {
        Use::Share => LoadTagFlags::NONE,
        Use::Own => LoadTagFlags::FOR_EDITOR,
    };
    instances().tag_load(source, tag, flags, current().as_ref())
}

/// `game`'s tags in `source` as the engine's level readers read them
/// (`blam_sim::tag_files::BackendTags`): through the instance table, in this
/// thread's load scope, so open documents and read recording apply.
pub(crate) fn source_tags(source: TagSource, game: blam_tags::game::GameId, definitions_root: &std::path::Path) -> blam_sim::tag_files::BackendTags {
    blam_sim::tag_files::BackendTags::new(Arc::new(source), game, definitions_root).with_instances(instances().clone(), current())
}

/// [`source_tags`] for a loose kit's tags folder.
pub(crate) fn loose_tags(
    tags_root: &std::path::Path,
    game: blam_tags::game::GameId,
    definitions_root: &std::path::Path,
) -> blam_sim::tag_files::BackendTags {
    let source = TagSource::LooseFolder { root: tags_root.to_path_buf(), game: Some(game), definitions_root: definitions_root.to_path_buf() };
    source_tags(source, game, definitions_root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::game::GameId;
    use crate::core::source::{TagEntry, TagEntryLocation, TagSource};
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    /// The switch is process-wide: the tests that turn it hold this.
    static SWITCH: Mutex<()> = Mutex::new(());

    fn reach() -> Option<PathBuf> {
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let file = tags.join("shaders/shader.render_method_definition");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
            return None;
        }
        Some(tags)
    }

    fn source(tags: &Path, game: GameId) -> TagSource {
        TagSource::LooseFolder { root: tags.to_path_buf(), game: Some(game), definitions_root: crate::core::bundled::locate_definitions_root() }
    }

    fn entry(path: &Path, group: &str) -> TagEntry {
        TagEntry {
            key: path.display().to_string(),
            display_path: path.display().to_string(),
            group_tag: crate::core::document::value::extension_to_group_tag_in_game(group, Some(GameId::HaloReach)).unwrap_or(0),
            group_name: Some(crate::core::source::intern_group_name(group)),
            location: TagEntryLocation::LooseFile(path.to_path_buf()),
        }
    }

    /// In a scope, a file read twice (in any letter case) is one parse and one
    /// tag, and readers on four threads at once share one read; the control:
    /// with the store off, each read is its own parse and its own tag.
    #[test]
    fn a_file_is_parsed_once_per_scope_and_shared() {
        let _held = SWITCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(tags) = reach() else { return };
        let source = source(&tags, GameId::HaloReach);
        let path = tags.join("shaders/shader.render_method_definition");
        let upper = PathBuf::from(path.to_string_lossy().replace("shaders/shader", "SHADERS/Shader"));
        let read = |path: &Path| crate::core::source::read_entry_shared(&source, &entry(path, "render_method_definition")).expect("reads");
        let (a, b) = scope(|| (read(&path), read(&upper)));
        assert!(Arc::ptr_eq(&a, &b), "one tag for the scope");
        let pins = instances().load_scope();
        let tags_read: Vec<Arc<TagFile>> = std::thread::scope(|threads| {
            let handles: Vec<_> = (0..4).map(|_| threads.spawn(|| within(&pins, || read(&path)))).collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(tags_read.windows(2).all(|pair| Arc::ptr_eq(&pair[0], &pair[1])), "the threads share one read");
        set_enabled(false);
        let (c, d) = scope(|| (read(&path), read(&path)));
        set_enabled(true);
        assert!(!Arc::ptr_eq(&c, &d), "control: the store off, each read parses");
        assert_eq!(c.write_to_bytes().unwrap(), a.write_to_bytes().unwrap(), "the shared tag is the tag");
    }

    /// Eight threads reading the same 60 files at once, in one scope: every
    /// read succeeds and each file is one tag for all of them. A waiter
    /// that came between a read's entry and its start used to set the
    /// read's result itself ("the read was abandoned"), failing it for
    /// everyone. Five rounds, each with a cleared store.
    #[test]
    fn readers_racing_for_the_same_files_all_get_them() {
        let _held = SWITCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(tags) = reach() else { return };
        let source = source(&tags, GameId::HaloReach);
        let mut files: Vec<PathBuf> = std::fs::read_dir(tags.join("shaders"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "hlsl_include" || e == "render_method_definition"))
            .collect();
        files.sort();
        files.truncate(60);
        let read_all = || -> Vec<Vec<Arc<TagFile>>> {
            let pins = instances().load_scope();
            std::thread::scope(|threads| {
                let handles: Vec<_> = (0..8)
                    .map(|n| {
                        let (pins, files, source) = (&pins, &files, &source);
                        threads.spawn(move || {
                            within(pins, || {
                                // Each thread in its own order, so they meet mid-read.
                                let mut order: Vec<&PathBuf> = files.iter().collect();
                                order.rotate_left(n * 7 % files.len().max(1));
                                let mut read: Vec<(usize, Arc<TagFile>)> = order
                                    .into_iter()
                                    .map(|path| {
                                        let group = path.extension().unwrap().to_str().unwrap();
                                        let at = files.iter().position(|f| f == path).unwrap();
                                        (at, crate::core::source::read_entry_shared(source, &entry(path, group)).unwrap_or_else(|e| panic!("{}: {e:#}", path.display())))
                                    })
                                    .collect();
                                read.sort_by_key(|(at, _)| *at);
                                read.into_iter().map(|(_, tag)| tag).collect::<Vec<_>>()
                            })
                        })
                    })
                    .collect();
                handles.into_iter().map(|h| h.join().unwrap()).collect()
            })
        };
        for _ in 0..5 {
            set_enabled(false);
            set_enabled(true);
            let read = read_all();
            for other in &read[1..] {
                assert!(read[0].iter().zip(other).all(|(a, b)| Arc::ptr_eq(a, b)), "one tag per file for every thread");
            }
        }
    }

    /// A kept tag whose file changes is read again (outside a scope, each use
    /// checks the file); one whose file is unchanged is the same tag. A read
    /// that fails is remembered for its scope only.
    #[test]
    fn a_changed_file_is_read_again_and_a_failure_lasts_one_scope() {
        let _held = SWITCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(tags) = reach() else { return };
        let dir = crate::core::test_kits::unique_temp_dir("tag-store");
        let copy = dir.join("shaders/shader.render_method_definition");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::copy(tags.join("shaders/shader.render_method_definition"), &copy).unwrap();
        let source = source(&dir, GameId::HaloReach);
        let read = |path: &Path| crate::core::source::read_entry_shared(&source, &entry(path, "render_method_definition"));
        let first = read(&copy).expect("reads");
        let again = read(&copy).expect("reads");
        assert!(Arc::ptr_eq(&first, &again), "unchanged: the kept tag");
        // Another tag's bytes in its place: another size, so another stamp.
        std::fs::copy(tags.join("shaders/decal.render_method_definition"), &copy).unwrap();
        let changed = read(&copy).expect("reads");
        assert!(!Arc::ptr_eq(&first, &changed), "changed on disk: read again");
        assert_ne!(first.write_to_bytes().unwrap(), changed.write_to_bytes().unwrap());

        let missing = dir.join("shaders/missing.render_method_definition");
        scope(|| {
            assert!(read(&missing).is_err());
            std::fs::copy(tags.join("shaders/decal.render_method_definition"), &missing).unwrap();
            assert!(read(&missing).is_err(), "a failure stands for the rest of its scope");
        });
        assert!(read(&missing).is_ok(), "the next scope reads it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A reader of its own copy outside a load adds nothing to the store,
    /// takes a copy of a kept tag, and a copy changes nothing kept.
    #[test]
    fn an_own_copy_is_a_copy() {
        let _held = SWITCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(tags) = reach() else { return };
        let source = source(&tags, GameId::HaloReach);
        let path = tags.join("shaders/decal.render_method_definition");
        let entry = entry(&path, "render_method_definition");
        let shared = crate::core::source::read_entry_shared(&source, &entry).expect("reads");
        let mut own = crate::core::source::read_entry(&source, &entry).expect("reads");
        assert_eq!(own.write_to_bytes().unwrap(), shared.write_to_bytes().unwrap());
        own.header.group_version += 1;
        let again = crate::core::source::read_entry_shared(&source, &entry).expect("reads");
        assert!(Arc::ptr_eq(&shared, &again));
        assert_ne!(again.header.group_version, own.header.group_version, "the kept tag is not the copy");
    }

    /// The kit's guardian scenario read the way the level readers read tags
    /// ([`loose_tags`]): the bytes parse as the scenario group, the read is
    /// recorded, and a missing tag does not read.
    #[test]
    fn a_loose_kit_scenario_reads_through_the_source() {
        use blam_sim::tag_files::TagProvider as _;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let rel = "levels\\multi\\guardian\\guardian";
        let file = tags.join("levels/multi/guardian/guardian.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = loose_tags(&tags, GameId::Halo3, &definitions);
        let tag = provider.read_tag("scenario", rel).expect("guardian reads");
        assert_eq!(tag.header.group_tag, u32::from_be_bytes(*b"scnr"));
        assert_eq!(provider.reads, [format!("scenario:{rel}")]);
        let missing = provider.read_tag("scenario", "levels\\multi\\guardian\\no_such_level");
        assert!(matches!(missing, Err(blam_sim::tag_files::TagLoadError::NotFound(_))), "a missing tag must not read");
    }

    /// F15: the scenario's open resource tags are read from the editor's
    /// copies as the scenario is. Each copy given is served, a later copy of
    /// a tag replaces the earlier one, and, the control, a tag with no copy
    /// still reads from the kit.
    #[test]
    fn every_copy_given_is_read_instead_of_its_file() {
        use blam_sim::tag_files::TagProvider as _;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let rel = "levels\\multi\\guardian\\guardian";
        let weapons = "levels\\multi\\guardian\\resources\\guardian";
        let file = tags.join("levels/multi/guardian/resources/guardian.scenario_weapons_resource");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let copy = |group: &str| TagFile::new(definitions.join(format!("halo3_mcc/{group}.json"))).unwrap();
        let group = |tag: &TagFile| tag.header.group_tag.to_be_bytes();
        let mut provider = loose_tags(&tags, GameId::Halo3, &definitions)
            .with_document("scenario", rel, copy("sound"))
            .with_document("scenario_scenery_resource", "Levels/Multi/Guardian/Resources/Guardian", copy("bitmap"))
            .with_document("scenario", rel, copy("shader"));
        assert_eq!(group(&provider.read_tag("scenario", rel).unwrap()), *b"rmsh", "the later copy of the scenario");
        assert_eq!(group(&provider.read_tag("scenario_scenery_resource", weapons).unwrap()), *b"bitm", "the resource tag's copy");
        assert_eq!(group(&provider.read_tag("scenario_weapons_resource", weapons).unwrap()), *b"*eap", "control: no copy, the kit's file");
    }
}
