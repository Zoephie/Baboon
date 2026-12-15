//! Parsed loose tags, shared by every reader that only looks at them
//! (TAG-LOAD step 2): the games' tag instance table, as a store.
//!
//! The games' tools load each tag once and hand every reference to it the one
//! instance (`tag_load_tracked`, which looks the name up before reading,
//! Reach tool `0x140A0BB60`; the same in the Halo 3 and Halo 4 MCC tools).
//! A Baboon level load opened 60–85 % of its tags again (a scenario 15 times,
//! a BSP 2–4 times, `shader.render_method_definition` 348 times), each a read
//! and a parse.
//!
//! Here a tag file read through [`super::read_entry_shared`] is kept as an
//! `Arc` and handed to the next reader of that file while the file is
//! unchanged (its [`TagFileStamp`]). Readers asking at once wait for one read.
//! What is kept, and for how long:
//!
//! - Inside a [`scope`] (a level or preview load), everything read is pinned
//!   until the scope ends: each tag is parsed once per load. A file is
//!   checked against its stamp once per scope.
//! - Outside scopes, tags under [`KEPT_FILE_BYTES`] stay in a store bounded
//!   by [`kept_budget`] (parsed bytes, least recently used out first); larger
//!   ones stay only while something holds them. Each use checks the stamp.
//! - A read that failed is remembered until the scope ends (or, outside one,
//!   not at all).
//!
//! Open documents come first, as before: [`super::reads::note_read`] is asked
//! before the store. A reader that wants its own copy to change
//! ([`super::read_entry`]) gets a copy of a kept tag (cheaper than a parse)
//! and adds nothing outside a scope.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use blam_tags::TagFile;

use blam_tags::tag_files::tag_files_sync::{TagFileCheck, TagFileStamp};

/// Files at least this large are not kept outside a scope (BSPs, lightmap
/// data, large bitmaps): a parsed one runs to hundreds of megabytes.
pub(crate) const KEPT_FILE_BYTES: u64 = 8 << 20;

/// The parsed bytes the store keeps outside scopes: a quarter of a gigabyte,
/// or less on a machine with little memory (a twentieth of it).
pub(crate) fn kept_budget() -> u64 {
    static BUDGET: OnceLock<u64> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        let memory = installed_memory().unwrap_or(8 << 30);
        (256u64 << 20).min(memory / 20)
    })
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

static ENABLED: AtomicBool = AtomicBool::new(true);

#[cfg(test)]
/// Keep tags (on by default). Off, every read parses its file, as before,
/// and what is kept goes (tests compare the two).
pub(crate) fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
    if !enabled {
        store().clear();
    }
}

/// What the store has done in this process (tests and measurements).
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StoreStats {
    /// Reads that parsed a file.
    pub parsed: u64,
    /// Reads answered with a kept tag.
    pub shared: u64,
    /// Kept tags found changed on disk and read again.
    pub stale: u64,
    /// Tags kept outside scopes now, and their parsed bytes.
    pub kept: usize,
    pub kept_bytes: u64,
}

static PARSED: AtomicU64 = AtomicU64::new(0);
static SHARED: AtomicU64 = AtomicU64::new(0);
static STALE: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
pub(crate) fn stats() -> StoreStats {
    let inner = store().inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    StoreStats {
        parsed: PARSED.load(Ordering::Relaxed),
        shared: SHARED.load(Ordering::Relaxed),
        stale: STALE.load(Ordering::Relaxed),
        kept: inner.entries.values().filter(|entry| entry.kept.is_some()).count(),
        kept_bytes: inner.kept_bytes,
    }
}

/// A read under way, shared by the readers that asked at once.
type Slot = Arc<OnceLock<Result<Arc<TagFile>, String>>>;

struct Entry {
    /// The read under way, until it settles.
    loading: Option<Slot>,
    /// Why the last read failed, for the rest of its scope.
    failed: Option<String>,
    /// The file as it was before it was read (`None` for a failure).
    stamp: Option<TagFileStamp>,
    /// The scope generation in which the stamp was last found current.
    checked: u64,
    /// The tag, while anything holds it.
    held: Weak<TagFile>,
    /// The tag kept outside scopes, with its parsed bytes.
    kept: Option<(Arc<TagFile>, u64)>,
    /// When it was last used ([`Inner::clock`]).
    used: u64,
    file_bytes: u64,
}

#[derive(Default)]
struct Inner {
    entries: HashMap<String, Entry>,
    kept_bytes: u64,
    /// The kept entries by last use, oldest first.
    kept_order: std::collections::BTreeMap<u64, String>,
    clock: u64,
}

struct Store {
    inner: Mutex<Inner>,
    /// Bumped as an outermost scope starts: a stamp checked in this
    /// generation is not checked again.
    generation: AtomicU64,
}

impl Store {
    #[cfg(test)]
    fn clear(&self) {
        *self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Inner::default();
    }
}

fn store() -> &'static Store {
    static STORE: OnceLock<Store> = OnceLock::new();
    STORE.get_or_init(|| Store { inner: Mutex::default(), generation: AtomicU64::new(1) })
}

/// What a scope holds: every tag read in it, pinned until it ends.
#[derive(Default)]
pub(crate) struct Pins {
    tags: Mutex<Vec<Arc<TagFile>>>,
    /// The generation the scope reads in.
    generation: u64,
}

impl Pins {
    fn pin(&self, tag: &Arc<TagFile>) {
        self.tags.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(Arc::clone(tag));
    }
}

thread_local! {
    static SCOPE: RefCell<Option<Arc<Pins>>> = const { RefCell::new(None) };
}

/// `work` as one load: each tag file it reads through the store is read and
/// parsed once, pinned until `work` returns, and checked against its file
/// once. A scope inside another is the outer one. Hand [`current`] to other
/// threads working for the same load ([`within`]).
pub(crate) fn scope<R>(work: impl FnOnce() -> R) -> R {
    if let Some(outer) = current() {
        return within(&outer, work);
    }
    let generation = store().generation.fetch_add(1, Ordering::Relaxed) + 1;
    let pins = Arc::new(Pins { tags: Mutex::default(), generation });
    let result = within(&pins, work);
    drop(pins);
    // Failures were for this load only; entries nothing holds go.
    let mut inner = store().inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    inner.entries.retain(|_, entry| entry.loading.is_some() || entry.kept.is_some() || entry.held.strong_count() > 0);
    result
}

/// The scope this thread reads in, if any.
pub(crate) fn current() -> Option<Arc<Pins>> {
    SCOPE.with(|scope| scope.borrow().clone())
}

/// `work` reading in `pins`' scope (a load's other threads).
pub(crate) fn within<R>(pins: &Arc<Pins>, work: impl FnOnce() -> R) -> R {
    struct Restore(Option<Arc<Pins>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            SCOPE.with(|scope| *scope.borrow_mut() = self.0.take());
        }
    }
    let _restore = Restore(SCOPE.with(|scope| scope.borrow_mut().replace(Arc::clone(pins))));
    work()
}

/// The key a file is kept under: its path, without letter case (the kits'
/// file systems ignore it, and references spell paths in any case).
fn key_of(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase()
}

/// How a reader takes the tag.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Use {
    /// Only looks: shares the kept tag, and a fresh read is kept.
    Share,
    /// Wants its own copy (the caller copies a shared tag): a fresh read is
    /// kept only inside a scope, where the load will want it again.
    Own,
}

/// What the store has for a file now.
enum Found {
    Tag(Arc<TagFile>),
    Failed(String),
    Waiting(Slot),
    /// This reader reads: its entry is made.
    Start(Slot),
    Nothing,
}

/// The tag in the file at `path`: kept, or read and parsed by `parse` (given
/// the file's bytes), then kept as [`Use`] and the module's rules say.
pub(crate) fn read(path: &Path, how: Use, parse: impl FnOnce(&[u8]) -> anyhow::Result<TagFile>) -> anyhow::Result<Arc<TagFile>> {
    #[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
    let fresh = |parse: Box<dyn FnOnce(&[u8]) -> anyhow::Result<TagFile> + '_>| -> anyhow::Result<Arc<TagFile>> {
        PARSED.fetch_add(1, Ordering::Relaxed);
        parse(&std::fs::read(path)?).map(Arc::new)
    };
    if !ENABLED.load(Ordering::Relaxed) {
        return fresh(Box::new(parse));
    }
    let pins = current();
    let generation = pins.as_ref().map_or(0, |pins| pins.generation);
    let key = key_of(path);
    let found = {
        let mut inner = store().inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.clock += 1;
        let clock = inner.clock;
        let Inner { entries, kept_order, .. } = &mut *inner;
        let found = match entries.get_mut(&key) {
            None => Found::Nothing,
            Some(entry) => {
                let checked_now = generation != 0 && entry.checked == generation;
                if let Some(slot) = &entry.loading {
                    Found::Waiting(Arc::clone(slot))
                } else if let Some(why) = entry.failed.as_ref().filter(|_| checked_now) {
                    Found::Failed(why.clone())
                } else if let Some(tag) = entry.held.upgrade() {
                    if checked_now || entry.stamp.as_ref().is_some_and(|stamp| stamp.check(path) == TagFileCheck::Same) {
                        entry.checked = entry.checked.max(generation);
                        let was = std::mem::replace(&mut entry.used, clock);
                        if entry.kept.is_some() {
                            kept_order.remove(&was);
                            kept_order.insert(clock, key.clone());
                        }
                        Found::Tag(tag)
                    } else {
                        STALE.fetch_add(1, Ordering::Relaxed);
                        Found::Nothing
                    }
                } else {
                    Found::Nothing
                }
            }
        };
        // A read to make is entered under the same lock as the lookup, so
        // two readers missing at once cannot both read (the second waits).
        match found {
            Found::Nothing if how == Use::Share => {
                let slot: Slot = Arc::default();
                inner.clock += 1;
                let used = inner.clock;
                if let Some(gone) = inner.entries.remove(&key)
                    && let Some((_, bytes)) = gone.kept
                {
                    inner.kept_bytes -= bytes;
                    inner.kept_order.remove(&gone.used);
                }
                let entry = Entry { loading: Some(Arc::clone(&slot)), failed: None, stamp: None, checked: generation, held: Weak::new(), kept: None, used, file_bytes: 0 };
                inner.entries.insert(key.clone(), entry);
                Found::Start(slot)
            }
            found => found,
        }
    };
    let read = match found {
        Found::Tag(tag) => {
            SHARED.fetch_add(1, Ordering::Relaxed);
            Ok(tag)
        }
        Found::Failed(why) => Err(why),
        Found::Waiting(slot) => {
            // Blocks until the reader under way has set it. Not
            // `get_or_init`: a waiter that came between the entry and the
            // reader's own start would set it first (an "abandoned" read
            // that failed the reader too: H2 Chief's shaders, riverworld's
            // structure shaders, through the prewarm threads' includes).
            let read = slot.wait().clone();
            if read.is_ok() {
                SHARED.fetch_add(1, Ordering::Relaxed);
            }
            read
        }
        Found::Nothing => {
            // A reader of its own copy takes the parse as it is: kept or
            // pinned, it would have to be copied for the reader.
            return fresh(Box::new(parse));
        }
        Found::Start(slot) => {
            // Stamped before the read: a change while reading reads again later.
            let stamp = TagFileStamp::of_file(path).ok();
            let file_bytes = std::fs::metadata(path).map_or(0, |m| m.len());
            // A panic in the parse sets the slot to a failure, so no waiter
            // is left waiting, then goes on up as before.
            let mut panicked = None;
            let read = slot
                .get_or_init(|| match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fresh(Box::new(parse)))) {
                    Ok(read) => read.map_err(|error| format!("{error:#}")),
                    Err(payload) => {
                        panicked = Some(payload);
                        Err("the tag's parse panicked".to_owned())
                    }
                })
                .clone();
            settle(&key, &slot, &read, stamp, file_bytes);
            if let Some(payload) = panicked {
                std::panic::resume_unwind(payload);
            }
            read
        }
    };
    let tag = read.map_err(anyhow::Error::msg)?;
    if let Some(pins) = &pins {
        pins.pin(&tag);
    }
    Ok(tag)
}

/// After a read: hold the tag weakly, keep a small one under the budget, and
/// let the read's slot go.
fn settle(key: &str, slot: &Slot, read: &Result<Arc<TagFile>, String>, stamp: Option<TagFileStamp>, file_bytes: u64) {
    let mut inner = store().inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(entry) = inner.entries.get_mut(key).filter(|entry| entry.loading.as_ref().is_some_and(|own| Arc::ptr_eq(own, slot))) else {
        return;
    };
    entry.loading = None;
    entry.file_bytes = file_bytes;
    let tag = match read {
        Ok(tag) => tag,
        Err(why) => {
            entry.failed = Some(why.clone());
            return;
        }
    };
    entry.stamp = stamp;
    entry.held = Arc::downgrade(tag);
    if file_bytes >= KEPT_FILE_BYTES {
        return;
    }
    // Estimated, not walked (a walk of every kept tag cost as much as a
    // copy): a parsed tag runs to about twice its file.
    let bytes = file_bytes.saturating_mul(2).max(4096);
    entry.kept = Some((Arc::clone(tag), bytes));
    let used = entry.used;
    inner.kept_bytes += bytes;
    inner.kept_order.insert(used, key.to_owned());
    let budget = kept_budget();
    while inner.kept_bytes > budget {
        let Some((_, oldest)) = inner.kept_order.pop_first() else { break };
        if let Some((_, bytes)) = inner.entries.get_mut(&oldest).and_then(|entry| entry.kept.take()) {
            inner.kept_bytes -= bytes;
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::game::GameId;
    use crate::core::source::{TagEntry, TagEntryLocation, TagSource};
    use std::path::PathBuf;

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
        let pins = Arc::new(Pins { tags: Mutex::default(), generation: store().generation.fetch_add(1, Ordering::Relaxed) + 1 });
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
            let pins = Arc::new(Pins { tags: Mutex::default(), generation: store().generation.fetch_add(1, Ordering::Relaxed) + 1 });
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
}
