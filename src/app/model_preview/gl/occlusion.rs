//! Lens flare occlusion read as the games read it: asynchronously.
//!
//! `rasterizer_occlusion_submit` (Ares `rasterizer_occlusion_queries.cpp`
//! 160-205) issues a flare's query only when none of its own is outstanding,
//! `rasterizer_occlusions_retrieve` (217-266; Reach 0x826686e8, Halo 4
//! 0x82b791c8) asks for results without flushing and leaves a query not yet
//! done pending, and `rasterizer_occlusions_get_result` (268-298) hands back
//! the last result that arrived, none (0 pixels) before the first. A flare not
//! submitted for more than `k_occlusion_query_timeout_frames` (3) frames is
//! dropped. So a new flare stays dark until its first result comes back, and
//! then lags its patch by a frame or more.

use std::cell::Cell;
use std::collections::HashMap;

use eframe::glow::{self, HasContext as _};

/// `k_occlusion_query_timeout_frames`.
const TIMEOUT_FRAMES: u64 = 3;

thread_local! {
    /// Whether a paint on this thread left a query pending, so another frame
    /// is owed to bring its result in.
    static OWED: Cell<bool> = const { Cell::new(false) };
}

/// Whether a paint since the last call left a flare's query pending, cleared
/// as it is read: the viewport paints on demand, so it asks for one more
/// frame to show what the query finds.
pub(in crate::app::model_preview) fn take_owed() -> bool {
    OWED.with(|owed| owed.replace(false))
}

/// What the bookkeeping asks of the GL: query objects made, polled, read and
/// deleted.
pub(in crate::app::model_preview) trait QueryBackend {
    type Query: Copy;
    fn create(&mut self) -> Option<Self::Query>;
    /// Whether the query's result is in, without waiting for it.
    fn available(&mut self, query: Self::Query) -> bool;
    /// The query's result, asked only once it is available.
    fn read(&mut self, query: Self::Query) -> u64;
    fn delete(&mut self, query: Self::Query);
}

/// One flare's queries: a set the patch draws under (Halo 3's and Reach's
/// passed and total, Halo 4's passed), whether they are out, the last counts
/// that came back, and the frame they were last submitted.
#[derive(Debug)]
struct FlareQueries<Q> {
    queries: Vec<Q>,
    pending: bool,
    counts: Option<Vec<u64>>,
    /// Whether the counts that came back last differ from those before.
    changed: bool,
    submitted: u64,
}

/// Every flare's queries in a slot, by the flare's index.
#[derive(Debug)]
pub(in crate::app::model_preview) struct OcclusionQueries<Q> {
    frame: u64,
    flares: HashMap<usize, FlareQueries<Q>>,
}

impl<Q> Default for OcclusionQueries<Q> {
    fn default() -> Self {
        Self {
            frame: 0,
            flares: HashMap::new(),
        }
    }
}

impl<Q: Copy> OcclusionQueries<Q> {
    /// A frame begins: what came back is kept, what is not done stays
    /// pending, and a flare not submitted for more than three frames is
    /// dropped with its queries.
    pub(in crate::app::model_preview) fn begin_frame<B: QueryBackend<Query = Q>>(
        &mut self,
        backend: &mut B,
    ) {
        self.frame += 1;
        let frame = self.frame;
        self.flares.retain(|_, flare| {
            if frame - flare.submitted > TIMEOUT_FRAMES {
                for query in &flare.queries {
                    backend.delete(*query);
                }
                return false;
            }
            if flare.pending && flare.queries.iter().all(|query| backend.available(*query)) {
                let counts: Vec<u64> = flare.queries.iter().map(|query| backend.read(*query)).collect();
                flare.changed = flare.counts.as_ref() != Some(&counts);
                flare.counts = Some(counts);
                flare.pending = false;
            }
            true
        });
    }

    /// Flare `key`'s last counts, none before its first result. Unless its
    /// queries are still out, its patch is drawn again under them now by
    /// `draw`, which gets `count` queries to begin and end around each draw.
    pub(in crate::app::model_preview) fn sample<B: QueryBackend<Query = Q>>(
        &mut self,
        backend: &mut B,
        key: usize,
        count: usize,
        draw: impl FnOnce(&[Q]),
    ) -> Option<&[u64]> {
        let frame = self.frame;
        if !self.flares.contains_key(&key) {
            let queries: Vec<Q> = (0..count).map_while(|_| backend.create()).collect();
            if queries.len() < count {
                for query in queries {
                    backend.delete(query);
                }
                return None;
            }
            self.flares.insert(
                key,
                FlareQueries {
                    queries,
                    pending: false,
                    counts: None,
                    changed: false,
                    submitted: frame,
                },
            );
        }
        let flare = self.flares.get_mut(&key)?;
        flare.submitted = frame;
        if !flare.pending {
            draw(&flare.queries);
            flare.pending = true;
        }
        // Another frame is owed while nothing has come back, or what came
        // back moved: once a result repeats, the picture has settled.
        if flare.counts.is_none() || std::mem::take(&mut flare.changed) {
            OWED.with(|owed| owed.set(true));
        }
        flare.counts.as_deref()
    }

    /// Every query deleted, for flares that are no longer these.
    pub(in crate::app::model_preview) fn clear<B: QueryBackend<Query = Q>>(&mut self, backend: &mut B) {
        for (_, flare) in self.flares.drain() {
            for query in flare.queries {
                backend.delete(query);
            }
        }
    }
}

/// The GL's `SAMPLES_PASSED` queries.
pub(in crate::app::model_preview) struct GlQueries<'a> {
    gl: &'a glow::Context,
}

impl<'a> GlQueries<'a> {
    /// # Safety
    ///
    /// The context must be current on this thread for as long as this lives,
    /// and no buffer may be bound to `GL_QUERY_BUFFER`.
    pub(in crate::app::model_preview) unsafe fn new(gl: &'a glow::Context) -> Self {
        Self { gl }
    }
}

impl QueryBackend for GlQueries<'_> {
    type Query = glow::NativeQuery;

    fn create(&mut self) -> Option<glow::NativeQuery> {
        // SAFETY: `GlQueries::new`'s contract keeps the context current.
        unsafe { self.gl.create_query() }.ok()
    }

    fn available(&mut self, query: glow::NativeQuery) -> bool {
        // SAFETY: `GlQueries::new`'s contract: the context is current and no
        // query buffer is bound.
        unsafe { super::query::result_available(self.gl, query) }
    }

    fn read(&mut self, query: glow::NativeQuery) -> u64 {
        // SAFETY: as `available`; the result is in, so this does not wait.
        unsafe { super::query::samples_passed(self.gl, query) }
    }

    fn delete(&mut self, query: glow::NativeQuery) {
        // SAFETY: `GlQueries::new`'s contract keeps the context current.
        unsafe { self.gl.delete_query(query) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Queries that come back when the test says, holding what it sets.
    #[derive(Default)]
    struct Fake {
        made: u32,
        ready: bool,
        result: u64,
        deleted: Vec<u32>,
        reads: usize,
    }

    impl QueryBackend for Fake {
        type Query = u32;
        fn create(&mut self) -> Option<u32> {
            self.made += 1;
            Some(self.made)
        }
        fn available(&mut self, _: u32) -> bool {
            self.ready
        }
        fn read(&mut self, _: u32) -> u64 {
            assert!(self.ready, "QUERY_RESULT read before it was available");
            self.reads += 1;
            self.result
        }
        fn delete(&mut self, query: u32) {
            self.deleted.push(query);
        }
    }

    /// WP13a-08: a new flare reads nothing until its result arrives, a
    /// pending query is not submitted again, the last result is kept, and a
    /// flare left unsubmitted for more than three frames is dropped.
    #[test]
    fn occlusion_is_read_a_frame_late_and_never_waited_for() {
        let mut fake = Fake::default();
        let mut book = OcclusionQueries::default();
        let mut draws = 0;
        book.begin_frame(&mut fake);
        assert_eq!(book.sample(&mut fake, 7, 2, |_| draws += 1), None, "dark until a result");
        assert_eq!(draws, 1);
        // Not back yet: still pending, not drawn again, still nothing.
        book.begin_frame(&mut fake);
        assert_eq!(book.sample(&mut fake, 7, 2, |_| draws += 1), None);
        assert_eq!((draws, fake.reads), (1, 0));
        fake.ready = true;
        fake.result = 40;
        book.begin_frame(&mut fake);
        assert_eq!(book.sample(&mut fake, 7, 2, |_| draws += 1), Some(&[40, 40][..]));
        assert_eq!(draws, 2, "submitted again once the last came back");
        fake.ready = false;
        book.begin_frame(&mut fake);
        assert_eq!(
            book.sample(&mut fake, 7, 2, |_| draws += 1),
            Some(&[40, 40][..]),
            "the last result stands while the next is out"
        );
        // The same counts again: settled, so no frame is owed.
        fake.ready = true;
        take_owed();
        book.begin_frame(&mut fake);
        book.sample(&mut fake, 7, 2, |_| draws += 1);
        assert!(!take_owed(), "a repeated result owes nothing");
        fake.result = 10;
        book.begin_frame(&mut fake);
        assert_eq!(book.sample(&mut fake, 7, 2, |_| draws += 1), Some(&[10, 10][..]));
        assert!(take_owed(), "a changed result owes a frame");
        assert!(!take_owed(), "read once");
        for _ in 0..4 {
            book.begin_frame(&mut fake);
        }
        assert_eq!(fake.deleted.len(), 2, "dropped after three frames unsubmitted");
    }
}
