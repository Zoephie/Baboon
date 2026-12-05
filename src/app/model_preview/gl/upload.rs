//! GL uploaded from a value a preview holds by `Arc`, kept while that same
//! value is the one drawn.

use std::sync::Arc;

/// What was uploaded from one `Arc<K>`, and the `Arc` itself. Holding it
/// keeps its address from going to a later preview's value, so a new load
/// always uploads its own, and an equal value read again (after an edit)
/// is not taken for the old one.
pub(in crate::app::model_preview) struct ArcKeyed<K, V> {
    held: Option<(Arc<K>, V)>,
}

impl<K, V> Default for ArcKeyed<K, V> {
    fn default() -> Self {
        Self { held: None }
    }
}

impl<K, V> ArcKeyed<K, V> {
    /// Whether what is held was uploaded from `now`: the same `Arc`, or
    /// nothing held for nothing.
    pub(in crate::app::model_preview) fn is_current(&self, now: Option<&Arc<K>>) -> bool {
        match (&self.held, now) {
            (Some((held, _)), Some(now)) => Arc::ptr_eq(held, now),
            (None, None) => true,
            _ => false,
        }
    }

    /// What was uploaded from `now`: kept if it already was, else what was
    /// held handed to `release` and `now` uploaded. None when `now` is.
    pub(in crate::app::model_preview) fn get_or_upload(
        &mut self,
        now: Option<&Arc<K>>,
        upload: impl FnOnce(&Arc<K>) -> V,
        release: impl FnOnce(V),
    ) -> Option<&V> {
        if !self.is_current(now) {
            if let Some((_, old)) = self.held.take() {
                release(old);
            }
            self.held = now.map(|now| (Arc::clone(now), upload(now)));
        }
        self.held.as_ref().map(|(_, uploaded)| uploaded)
    }

    /// What is held, given up to be deleted.
    pub(in crate::app::model_preview) fn into_uploaded(self) -> Option<V> {
        self.held.map(|(_, uploaded)| uploaded)
    }

    /// What is held, whatever it was uploaded from.
    pub(in crate::app::model_preview) fn get(&self) -> Option<&V> {
        self.held.as_ref().map(|(_, uploaded)| uploaded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An upload is kept for the same `Arc`, not for an equal value in a
    /// new one (a later load's), and goes when the value does.
    #[test]
    fn an_upload_is_current_only_for_the_same_arc() {
        let mut keyed = ArcKeyed::<u8, u32>::default();
        assert!(keyed.is_current(None));
        let first = Arc::new(7);
        let mut uploads = 0;
        let mut released = Vec::new();
        for _ in 0..2 {
            let held = keyed.get_or_upload(Some(&first), |_| { uploads += 1; uploads }, |old| released.push(old));
            assert_eq!(held, Some(&1));
        }
        assert_eq!(uploads, 1, "the same Arc uploads once");
        assert!(keyed.is_current(Some(&first.clone())));
        let equal = Arc::new(7);
        assert!(!keyed.is_current(Some(&equal)), "an equal value in a new Arc is another load's");
        keyed.get_or_upload(Some(&equal), |_| 2, |old| released.push(old));
        assert_eq!(released, [1]);
        assert_eq!(keyed.get_or_upload(None, |_| 3, |old| released.push(old)), None);
        assert_eq!(released, [1, 2]);
        assert!(keyed.is_current(None));
    }
}
