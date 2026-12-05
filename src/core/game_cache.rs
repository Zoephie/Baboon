//! The two cache shapes the editor's lookups share, so each lookup states only
//! what it loads and when that goes stale, not another mutex and map.
//!
//! - [`LoadCache`]: loaded once per key for the session, behind one lock, with
//!   its two common keys named: [`DefinitionsCache`] (a definitions folder and
//!   a game) and [`GameCache`] (a game). A hit compares the key in place, so it
//!   allocates nothing: the editor asks for these on every row it draws, every
//!   frame, and a `(PathBuf, GameId)` map key copied a path per ask.
//! - [`RevisionCache`]: a bounded, per-thread map of things built from a
//!   document or the files a kit holds, rebuilt when what they were built from
//!   has moved on.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use crate::core::game::GameId;

/// Values loaded once per key and kept for the session. Keys are few (games
/// times definitions folders), so a scan comparing keys in place beats
/// hashing one.
pub(crate) struct LoadCache<K, V> {
    entries: Mutex<Vec<(K, V)>>,
}

/// Loaded once per definitions folder and game.
pub(crate) type DefinitionsCache<V> = LoadCache<(PathBuf, GameId), V>;

/// Loaded once per game.
pub(crate) type GameCache<V> = LoadCache<GameId, V>;

impl<K, V: Clone> LoadCache<K, V> {
    pub(crate) const fn new() -> Self {
        Self { entries: Mutex::new(Vec::new()) }
    }

    /// The value held under the key `is_key` picks while `fresh` says it
    /// still holds; otherwise `load`ed and kept under `key()`.
    ///
    /// The load runs under the lock, so two threads asking at once load once.
    /// A poisoned lock is recovered: the entries are only ever whole values.
    pub(crate) fn get_or_load(
        &self,
        is_key: impl Fn(&K) -> bool,
        fresh: impl FnOnce(&V) -> bool,
        key: impl FnOnce() -> K,
        load: impl FnOnce() -> V,
    ) -> V {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(index) = entries.iter().position(|(held, _)| is_key(held)) {
            if fresh(&entries[index].1) {
                return entries[index].1.clone();
            }
            entries.swap_remove(index);
        }
        let value = load();
        entries.push((key(), value.clone()));
        value
    }
}

impl<V: Clone> LoadCache<(PathBuf, GameId), V> {
    /// `game`'s value from the definitions folder `root`, `load`ed from it
    /// the first time. A source with no definitions folder of its own (a
    /// Campaign Evolved mount, a monolithic cache) passes `None` and reads
    /// the bundled one.
    pub(crate) fn get(&self, root: Option<&Path>, game: GameId, load: impl FnOnce(&Path) -> V) -> V {
        let root = root.unwrap_or_else(|| bundled_definitions_root());
        self.get_or_load(
            |(held_root, held_game)| *held_game == game && held_root == root,
            |_| true,
            || (root.to_path_buf(), game),
            || load(root),
        )
    }
}

impl<V: Clone> LoadCache<GameId, V> {
    /// `game`'s value, `load`ed the first time it is asked for.
    pub(crate) fn get(&self, game: GameId, load: impl FnOnce() -> V) -> V {
        self.get_or_load(|held| *held == game, |_| true, || game, load)
    }
}

/// The bundled definitions folder, borrowed: [`crate::core::bundled::locate_definitions_root`]
/// answers once per process but hands out a copy of the path each call.
pub(crate) fn bundled_definitions_root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(crate::core::bundled::locate_definitions_root)
}

/// A map that keeps at most `capacity` entries, dropping the one used longest
/// ago to make room, whose entries are rebuilt once what they were built from
/// has moved on. Each entry carries its own stamp (the document revision, the
/// files it read); the caller says whether it is still current.
///
/// The string editors' caches are thread-local and live for the session, so
/// without a bound everything a menu ever read would stay resident, kits long
/// closed included.
pub(crate) struct RevisionCache<K, V> {
    capacity: usize,
    tick: u64,
    entries: HashMap<K, (u64, V)>,
}

impl<K: Hash + Eq, V> RevisionCache<K, V> {
    pub(crate) fn new(capacity: usize) -> Self {
        Self { capacity: capacity.max(1), tick: 0, entries: HashMap::new() }
    }

    /// The entry for `key`, marked as just used.
    pub(crate) fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.tick += 1;
        let tick = self.tick;
        self.entries.get_mut(key).map(|(used, value)| {
            *used = tick;
            value
        })
    }

    /// Keep `value` under `key`, dropping the entry used longest ago when
    /// full and `key` is new.
    pub(crate) fn insert(&mut self, key: K, value: V)
    where
        K: Clone,
    {
        self.tick += 1;
        if !self.entries.contains_key(&key) && self.entries.len() >= self.capacity {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
        self.entries.insert(key, (self.tick, value));
    }

    /// The entry for `key` while `current` says it still holds; otherwise
    /// `build`, kept under `key`. A hit allocates no key.
    pub(crate) fn get_or_build<Q>(
        &mut self,
        key: &Q,
        current: impl FnOnce(&mut V) -> bool,
        build: impl FnOnce() -> V,
    ) -> &mut V
    where
        K: Borrow<Q> + Clone,
        Q: Hash + Eq + ToOwned<Owned = K> + ?Sized,
    {
        let held = self.get_mut(key).is_some_and(current);
        if !held {
            self.insert(key.to_owned(), build());
        }
        &mut self.entries.get_mut(key).expect("an entry was just found or kept").1
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A definitions cache loads again when the folder or the game moves,
    /// and not when the same pair is asked for again.
    #[test]
    fn a_definitions_cache_reloads_only_when_its_folder_or_game_moves() {
        let cache: DefinitionsCache<String> = LoadCache::new();
        let loads = Cell::new(0);
        let get = |root: &str, game: GameId| {
            cache.get(Some(Path::new(root)), game, |root| {
                loads.set(loads.get() + 1);
                format!("{}|{}", root.display(), game.as_str())
            })
        };
        assert_eq!(get("a", GameId::Halo3), "a|halo3_mcc");
        assert_eq!(get("a", GameId::Halo3), "a|halo3_mcc");
        assert_eq!(loads.get(), 1, "the same folder and game hit");
        assert_eq!(get("b", GameId::Halo3), "b|halo3_mcc");
        assert_eq!(loads.get(), 2, "another folder loads");
        assert_eq!(get("a", GameId::HaloReach), "a|haloreach_mcc");
        assert_eq!(loads.get(), 3, "another game loads");
        get("a", GameId::Halo3);
        get("b", GameId::Halo3);
        assert_eq!(loads.get(), 3, "each pair is held");
    }

    /// No folder reads the bundled one: it shares the bundled folder's entry.
    #[test]
    fn a_definitions_cache_without_a_folder_reads_the_bundled_one() {
        let cache: DefinitionsCache<PathBuf> = LoadCache::new();
        let loads = Cell::new(0);
        let get = |root: Option<&Path>| {
            cache.get(root, GameId::Halo3, |root| {
                loads.set(loads.get() + 1);
                root.to_path_buf()
            })
        };
        assert_eq!(get(None), bundled_definitions_root());
        assert_eq!(get(Some(bundled_definitions_root())), bundled_definitions_root());
        assert_eq!(loads.get(), 1);
        get(Some(Path::new("elsewhere")));
        assert_eq!(loads.get(), 2, "a folder of its own is not the bundled one");
    }

    /// A game cache loads each game once.
    #[test]
    fn a_game_cache_reloads_only_for_another_game() {
        let cache: GameCache<u32> = LoadCache::new();
        let loads = Cell::new(0);
        let get = |game: GameId| {
            cache.get(game, || {
                loads.set(loads.get() + 1);
                loads.get()
            })
        };
        assert_eq!(get(GameId::Halo3), 1);
        assert_eq!(get(GameId::Halo3), 1);
        assert_eq!(get(GameId::Halo2), 2);
        assert_eq!(get(GameId::Halo3), 1);
        assert_eq!(loads.get(), 2);
    }

    /// An entry that is no longer fresh is replaced, not added beside.
    #[test]
    fn a_stale_entry_is_loaded_again_in_place() {
        let cache: LoadCache<u8, u32> = LoadCache::new();
        let get = |fresh: bool, value: u32| cache.get_or_load(|key| *key == 1, |_| fresh, || 1, || value);
        assert_eq!(get(true, 10), 10);
        assert_eq!(get(true, 20), 10, "fresh: held");
        assert_eq!(get(false, 30), 30, "stale: loaded again");
        assert_eq!(get(true, 40), 30);
        assert_eq!(cache.entries.lock().unwrap().len(), 1);
    }

    /// A revision cache rebuilds an entry once its stamp moves, and not
    /// while it holds.
    #[test]
    fn a_revision_cache_rebuilds_only_when_the_stamp_moves() {
        let mut cache: RevisionCache<String, (u64, u32)> = RevisionCache::new(4);
        let mut builds = 0;
        let mut get = |cache: &mut RevisionCache<String, (u64, u32)>, revision: u64| {
            cache
                .get_or_build("tag", |(held, _)| *held == revision, || {
                    builds += 1;
                    (revision, builds)
                })
                .1
        };
        assert_eq!(get(&mut cache, 1), 1);
        assert_eq!(get(&mut cache, 1), 1, "same revision: held");
        assert_eq!(get(&mut cache, 2), 2, "the revision moved: rebuilt");
        assert_eq!(get(&mut cache, 2), 2);
        assert_eq!(cache.len(), 1);
    }

    /// The caches keep only the entries used most recently: past the bound,
    /// the one used longest ago goes, and a lookup counts as a use.
    #[test]
    fn a_revision_cache_drops_the_entry_used_longest_ago() {
        let mut cache = RevisionCache::new(2);
        cache.insert(PathBuf::from("a"), 1);
        cache.insert(PathBuf::from("b"), 2);
        assert_eq!(cache.get_mut(Path::new("a")).copied(), Some(1));
        cache.insert(PathBuf::from("c"), 3);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.get_mut(Path::new("b")), None, "b was used longest ago");
        assert_eq!(cache.get_mut(Path::new("a")).copied(), Some(1));
        assert_eq!(cache.get_mut(Path::new("c")).copied(), Some(3));
        // Replacing a held key evicts nothing.
        cache.insert(PathBuf::from("c"), 4);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.get_mut(Path::new("a")).copied(), Some(1));
    }
}
