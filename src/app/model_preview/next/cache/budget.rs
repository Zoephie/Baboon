//! The memory budget: unreferenced textures and meshes are evicted least
//! recently used first. Owned by B-2.
//!
//! "Unreferenced" means not used in the current frame and not pinned: a
//! frame that needs more than the budget keeps all it uses and goes over
//! until the next trim, so the scene always draws whole; what it stops
//! using goes first. The budget covers textures and meshes together.

use std::collections::HashMap;
use std::hash::Hash;

use super::{MeshCache, ResourceCaches, ShaderCache, TextureCache};
use crate::app::model_preview::next::gpu::{Gpu, PipelineCache, SamplerCache};

/// The budget, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    pub limit_bytes: u64,
}

impl Budget {
    /// No limit.
    pub const UNLIMITED: Budget = Budget { limit_bytes: u64::MAX };
}

impl Default for Budget {
    /// 2 GiB: the default zone set of the largest level measured draws
    /// 1.9 GiB of bitmaps (H4 `m60_rescue` `peak`, 7-phase0-measurements).
    fn default() -> Self {
        Budget { limit_bytes: 2 << 30 }
    }
}

/// What a cache did, counted since it was made.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub inserts: u64,
    pub evictions: u64,
    pub evicted_bytes: u64,
}

struct LruEntry<V> {
    value: V,
    bytes: u64,
    last_used: u64,
    pinned: u32,
}

/// Values by key with their sizes and the frame each was last used in.
pub struct LruStore<K, V> {
    entries: HashMap<K, LruEntry<V>>,
    bytes: u64,
    frame: u64,
    pub stats: CacheStats,
}

impl<K, V> Default for LruStore<K, V> {
    fn default() -> Self {
        Self { entries: HashMap::new(), bytes: 0, frame: 1, stats: CacheStats::default() }
    }
}

impl<K: Eq + Hash + Clone, V> LruStore<K, V> {
    /// Start a frame: what was used before it is unreferenced until used
    /// again.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
    }

    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// `key`'s value, marked used this frame; counts a hit or a miss.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        let frame = self.frame;
        match self.entries.get_mut(key) {
            Some(entry) => {
                self.stats.hits += 1;
                entry.last_used = frame;
                Some(&entry.value)
            }
            None => {
                self.stats.misses += 1;
                None
            }
        }
    }

    pub fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    /// Keep `value` under `key`, `bytes` large, used this frame.
    pub fn insert(&mut self, key: K, value: V, bytes: u64) -> &V {
        if let Some(old) = self.entries.remove(&key) {
            self.bytes -= old.bytes;
        }
        self.bytes += bytes;
        self.stats.inserts += 1;
        let frame = self.frame;
        &self.entries.entry(key).or_insert(LruEntry { value, bytes, last_used: frame, pinned: 0 }).value
    }

    /// Keep `key` however long it goes unused, until unpinned.
    pub fn pin(&mut self, key: &K) {
        if let Some(entry) = self.entries.get_mut(key) {
            entry.pinned += 1;
        }
    }

    pub fn unpin(&mut self, key: &K) {
        if let Some(entry) = self.entries.get_mut(key) {
            entry.pinned = entry.pinned.saturating_sub(1);
        }
    }

    /// Bytes held.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The least recently used unreferenced entry: its last frame and key.
    pub fn oldest_evictable(&self) -> Option<(u64, K)> {
        self.entries
            .iter()
            .filter(|(_, e)| e.pinned == 0 && e.last_used < self.frame)
            .min_by_key(|(_, e)| e.last_used)
            .map(|(k, e)| (e.last_used, k.clone()))
    }

    /// Drop `key`, counting an eviction.
    pub fn evict(&mut self, key: &K) -> bool {
        let Some(entry) = self.entries.remove(key) else { return false };
        self.bytes -= entry.bytes;
        self.stats.evictions += 1;
        self.stats.evicted_bytes += entry.bytes;
        true
    }

    /// Evict least recently used unreferenced entries until at most
    /// `limit` bytes are held or none is left to evict; how many went.
    pub fn trim(&mut self, limit: u64) -> u64 {
        let mut evicted = 0;
        while self.bytes > limit {
            let Some((_, key)) = self.oldest_evictable() else { break };
            self.evict(&key);
            evicted += 1;
        }
        evicted
    }
}

/// Trim two stores under one limit, oldest first across both; how many
/// entries of each went.
pub fn trim_pair<K1, V1, K2, V2>(a: &mut LruStore<K1, V1>, b: &mut LruStore<K2, V2>, limit: u64) -> (u64, u64)
where
    K1: Eq + Hash + Clone,
    K2: Eq + Hash + Clone,
{
    let mut evicted = (0, 0);
    while a.bytes() + b.bytes() > limit {
        match (a.oldest_evictable(), b.oldest_evictable()) {
            (Some((fa, ka)), Some((fb, _))) if fa <= fb => {
                a.evict(&ka);
                evicted.0 += 1;
            }
            (_, Some((_, kb))) => {
                b.evict(&kb);
                evicted.1 += 1;
            }
            (Some((_, ka)), None) => {
                a.evict(&ka);
                evicted.0 += 1;
            }
            (None, None) => break,
        }
    }
    evicted
}

impl ResourceCaches {
    /// Empty caches on `gpu` under `budget`, with the plain frame's shaders
    /// registered and the design's eight pipeline workers.
    pub fn new(gpu: &Gpu, budget: Budget) -> Self {
        let mut shaders = ShaderCache::default();
        crate::app::model_preview::next::stages::plain::register(&mut shaders);
        Self {
            textures: TextureCache::default(),
            meshes: MeshCache::default(),
            shaders,
            pipelines: PipelineCache::new(gpu, PipelineCache::DEFAULT_THREADS),
            samplers: SamplerCache::default(),
            budget,
        }
    }

    /// Start a frame: everything becomes unreferenced until a draw uses it.
    pub fn begin_frame(&mut self) {
        self.textures.store.begin_frame();
        self.meshes.store.begin_frame();
    }

    /// End a frame: trim textures and meshes to the budget; the evictions
    /// of each.
    pub fn end_frame(&mut self) -> (u64, u64) {
        trim_pair(&mut self.textures.store, &mut self.meshes.store, self.budget.limit_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_evicts_the_oldest_unreferenced_first() {
        let mut store: LruStore<&str, u32> = LruStore::default();
        store.insert("a", 1, 100);
        store.begin_frame();
        store.insert("b", 2, 100);
        store.begin_frame();
        store.insert("c", 3, 100);
        assert_eq!(store.get(&"a"), Some(&1), "a is used again in frame 3");
        assert_eq!(store.get(&"z"), None);
        assert_eq!((store.stats.hits, store.stats.misses), (1, 1));
        store.begin_frame();
        // Frame 4: a was used in 3, b in 2, c in 3. Over a 150-byte limit b
        // goes first, then the older of a and c.
        assert_eq!(store.trim(250), 1);
        assert!(!store.contains(&"b") && store.contains(&"a") && store.contains(&"c"));
        assert_eq!(store.trim(150), 1);
        assert_eq!(store.len(), 1);
        assert_eq!(store.stats.evictions, 2);
        assert_eq!(store.stats.evicted_bytes, 200);
    }

    #[test]
    fn what_this_frame_uses_or_pins_stays_over_budget() {
        let mut store: LruStore<u32, ()> = LruStore::default();
        for key in 0..4 {
            store.insert(key, (), 100);
        }
        // All used this frame: nothing can go, however small the limit.
        assert_eq!(store.trim(0), 0);
        assert_eq!(store.bytes(), 400);
        store.begin_frame();
        store.pin(&2);
        let _ = store.get(&3);
        assert_eq!(store.trim(0), 2, "0 and 1 go; 2 is pinned, 3 used this frame");
        assert!(store.contains(&2) && store.contains(&3));
        store.begin_frame();
        store.unpin(&2);
        assert_eq!(store.trim(0), 2);
        assert!(store.is_empty() && store.bytes() == 0);
        // A replaced value's bytes are not counted twice.
        store.insert(9, (), 10);
        store.insert(9, (), 30);
        assert_eq!(store.bytes(), 30);
    }

    #[test]
    fn one_budget_covers_textures_and_meshes() {
        let mut textures: LruStore<u32, ()> = LruStore::default();
        let mut meshes: LruStore<u32, ()> = LruStore::default();
        textures.insert(0, (), 100);
        meshes.insert(0, (), 100);
        textures.begin_frame();
        meshes.begin_frame();
        textures.insert(1, (), 100);
        meshes.insert(1, (), 100);
        textures.begin_frame();
        meshes.begin_frame();
        // 400 held, 250 allowed: the two frame-1 entries go (texture first
        // on a tie), the frame-2 ones stay.
        assert_eq!(trim_pair(&mut textures, &mut meshes, 250), (1, 1));
        assert!(textures.contains(&1) && meshes.contains(&1));
        assert_eq!(trim_pair(&mut textures, &mut meshes, u64::MAX), (0, 0), "an unlimited budget evicts nothing");
        assert_eq!(Budget::UNLIMITED.limit_bytes, u64::MAX);
    }
}
