//! Bitmap tags shared by the texture decodes of one burst (TAG-LOAD W1).
//!
//! A level's textures name one image of a bitmap each, and each image's
//! [`super::textures::TextureSource::load`] read and parsed the whole bitmap
//! tag for itself: Halo 2's 03a_oldmombasa read its 85 MB lightmap bitmap 48
//! times for its first frame (4.1 GB), a Reach level's cubemaps bitmap 20
//! times. Within a burst the first image's load reads the tag, and the
//! burst's other images share it.
//!
//! A burst is what the decoder workers decode until their queue runs dry
//! (each worker clears it on finding nothing queued), or, with no workers,
//! one frame ([`super::textures::TextureCache::upload_decoded`] clears it at
//! the frame's start). So nothing is held once the decodes that wanted it are
//! done. A load outside any burst reads the tag as before.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use blam_tags::TagFile;

use crate::core::source::TagSource;

/// A tag read once for a burst: the read's result, which every load in the
/// burst that asks for it shares (a load asking while another reads waits).
type Slot = Arc<OnceLock<Result<Arc<TagFile>, String>>>;

/// The bitmap tags one burst of texture decodes has read.
#[derive(Default)]
pub struct BurstTags {
    slots: Mutex<HashMap<String, Slot>>,
    /// Tags read, for tests and measurements.
    reads: std::sync::atomic::AtomicUsize,
}

impl BurstTags {
    /// Let go of every tag read so far: the burst is over.
    pub fn clear(&self) {
        self.slots.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    }

    /// Tags read from their sources through this burst so far.
    #[cfg(test)]
    pub fn reads(&self) -> usize {
        self.reads.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Tags held now.
    #[cfg(test)]
    pub fn held(&self) -> usize {
        self.slots.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len()
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Arc<BurstTags>>> = const { RefCell::new(None) };
}

/// `work` with `burst` as this thread's burst: the bitmap tags it reads
/// through [`bitmap_tag`] are shared with the burst's other loads.
pub fn within<R>(burst: &Arc<BurstTags>, work: impl FnOnce() -> R) -> R {
    struct Restore(Option<Arc<BurstTags>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.with(|current| *current.borrow_mut() = self.0.take());
        }
    }
    let _restore = Restore(CURRENT.with(|current| current.borrow_mut().replace(Arc::clone(burst))));
    work()
}

/// The bitmap tag `path` of `source`, read through this thread's burst if it
/// has one (shared with the burst's other loads), else read afresh.
pub fn bitmap_tag(source: &TagSource, path: &str) -> Result<Arc<TagFile>, String> {
    let read = || {
        crate::app::export::load_referenced_tag_shared(source, path, "bitmap", *b"bitm").map_err(|e| format!("{path}: {e:#}"))
    };
    let Some(burst) = CURRENT.with(|current| current.borrow().clone()) else {
        return read();
    };
    let key = format!("{}|{}", source.root_path().display(), path.replace('/', "\\").to_ascii_lowercase());
    let slot = Arc::clone(burst.slots.lock().unwrap_or_else(std::sync::PoisonError::into_inner).entry(key).or_default());
    slot.get_or_init(|| {
        burst.reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        read()
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::cache::textures::TextureSource;
    use crate::core::game::GameId;

    /// 03a_oldmombasa's lightmap bitmap, as its level view binds its pages.
    const LIGHTMAP: &str = "scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa_earthcity_1_lightmap_bitmaps";

    fn h2_source() -> Option<TagSource> {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let file = tags.join(format!("{}.bitmap", LIGHTMAP.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return None;
        }
        Some(TagSource::LooseFolder { root: tags, game: Some(GameId::Halo2), definitions_root: crate::core::bundled::locate_definitions_root() })
    }

    /// Every page of the lightmap decoded in one burst reads the bitmap once
    /// and decodes each page to the same texture as a load outside a burst,
    /// which reads it per page (the control: the old behaviour, still what
    /// a load with no burst does). Prints both times.
    #[test]
    fn a_bursts_pages_read_their_bitmap_once_and_decode_the_same() {
        use crate::app::model_preview::next::games::halo2::level::H2LightmapSource;
        let Some(source) = h2_source() else { return };
        let pages = 12;
        let page = |image: usize| H2LightmapSource { source: source.clone(), path: LIGHTMAP.to_owned(), image };
        let digest = |loaded: Result<crate::app::model_preview::next::cache::textures::OwnedTexture, String>| {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            match loaded.expect("the page decodes") {
                crate::app::model_preview::next::cache::textures::OwnedTexture::Bitmap { width, height, mips, bytes, .. }
                | crate::app::model_preview::next::cache::textures::OwnedTexture::Raw { width, height, mips, bytes, .. } => {
                    (width, height, mips, bytes).hash(&mut hasher);
                }
            }
            hasher.finish()
        };
        let start = std::time::Instant::now();
        let alone: Vec<u64> = (0..pages).map(|image| digest(page(image).load())).collect();
        let each = start.elapsed();
        let burst = Arc::new(BurstTags::default());
        let start = std::time::Instant::now();
        let shared: Vec<u64> = within(&burst, || (0..pages).map(|image| digest(page(image).load())).collect());
        let once = start.elapsed();
        println!("{pages} lightmap pages: read per page {each:?}, one read per burst {once:?} ({} read)", burst.reads());
        assert_eq!(shared, alone, "a page decodes the same from the shared tag");
        assert_eq!(burst.reads(), 1, "one read for the burst");
        assert_eq!(burst.held(), 1);
        burst.clear();
        assert_eq!(burst.held(), 0, "a cleared burst holds nothing");
        within(&burst, || digest(page(0).load()));
        assert_eq!(burst.reads(), 2, "after the burst, the bitmap is read again");
    }

    /// Loads on several threads in one burst read a bitmap once: the
    /// others wait for the first read and share it. Outside a burst, a
    /// thread's load does not see another thread's burst.
    #[test]
    fn concurrent_loads_in_a_burst_share_one_read() {
        let Some(source) = h2_source() else { return };
        let burst = Arc::new(BurstTags::default());
        std::thread::scope(|scope| {
            for _ in 0..4 {
                let (burst, source) = (Arc::clone(&burst), source.clone());
                scope.spawn(move || within(&burst, || bitmap_tag(&source, LIGHTMAP).expect("reads")));
            }
        });
        assert_eq!(burst.reads(), 1);
        let outside = bitmap_tag(&source, LIGHTMAP).expect("reads");
        assert_eq!(burst.reads(), 1, "a load outside the burst reads for itself");
        drop(outside);
        let missing = within(&burst, || bitmap_tag(&source, "no\\such\\bitmap"));
        assert!(missing.is_err());
        assert!(within(&burst, || bitmap_tag(&source, "NO/SUCH/BITMAP")).is_err(), "a failure is shared too, by any spelling");
        assert_eq!(burst.reads(), 2);
    }
}
