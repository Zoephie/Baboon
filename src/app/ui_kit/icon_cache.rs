//! The one shape every recoloured-icon cache takes: a per-thread map from
//! what an icon was drawn from (icon, colours, state) to what was made from
//! it, emptied when a theme changes colours.
//!
//! The caches are keyed by colour, so each colour a theme was ever drawn in
//! would stay; `recoloured_icons` empties them all once a theme change
//! settles.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

/// Recoloured icon artwork, made once per key. `V` is the SVG's bytes, or the
/// image URI with them for a cache that hands its URIs back when emptied.
pub(super) struct IconCache<K, V = Arc<[u8]>>(RefCell<HashMap<K, V>>);

impl<K, V> Default for IconCache<K, V> {
    fn default() -> Self {
        Self(RefCell::new(HashMap::new()))
    }
}

impl<K: Eq + Hash, V: Clone> IconCache<K, V> {
    /// The artwork for `key`, made by `make` the first time it is asked for.
    /// `make` must not reach this cache: it runs while the cache is borrowed.
    pub(super) fn get_or_make(&self, key: K, make: impl FnOnce() -> V) -> V {
        self.0.borrow_mut().entry(key).or_insert_with(make).clone()
    }

    /// Empties the cache, for a theme that changed colours.
    pub(super) fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    /// Empties the cache and gives back what it held.
    pub(super) fn drain_values(&self) -> Vec<V> {
        self.0.borrow_mut().drain().map(|(_, value)| value).collect()
    }

    /// How many colourings it holds.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.0.borrow().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each key is made once, and emptying the cache lets the next ask make it
    /// again.
    #[test]
    fn a_colouring_is_made_once_until_the_cache_is_emptied() {
        let cache: IconCache<(u8, bool)> = IconCache::default();
        let mut made = 0;
        for _ in 0..3 {
            cache.get_or_make((1, true), || {
                made += 1;
                Arc::from(&b"svg"[..])
            });
        }
        assert_eq!((made, cache.len()), (1, 1));
        cache.get_or_make((2, true), || Arc::from(&b"other"[..]));
        assert_eq!(cache.len(), 2);
        cache.clear();
        assert_eq!(cache.len(), 0);
        cache.get_or_make((1, true), || {
            made += 1;
            Arc::from(&b"svg"[..])
        });
        assert_eq!(made, 2);
    }

    #[test]
    fn draining_hands_back_every_value_once() {
        let cache: IconCache<u8, (String, Arc<[u8]>)> = IconCache::default();
        for key in 0..4 {
            cache.get_or_make(key, || (format!("bytes://icon-{key}.svg"), Arc::from(&b""[..])));
        }
        let mut uris: Vec<String> = cache.drain_values().into_iter().map(|(uri, _)| uri).collect();
        uris.sort();
        assert_eq!(uris.len(), 4);
        assert!(cache.drain_values().is_empty());
    }
}
