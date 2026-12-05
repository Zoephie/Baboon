//! In-memory cache of every tag's searchable text, so repeat field-value
//! It owns this focused support concern; application workflow coordination and unrelated UI behavior belong elsewhere.
//! searches are instant (no per-query tag reads). Built once per session in the
//! background and invalidated whenever the source changes (generation bump).
//! Not persisted to disk yet — that's a safe follow-up.

#[derive(Default)]
pub(in crate::app) struct FieldValueIndex {
    generation: u64,
    ready: bool,
    /// The generation a build in flight is reading, if one is. Named, so a
    /// stale build ending clears only its own mark and never a newer one's.
    building: Option<u64>,
    /// (entry key, lowercased searchable blob) for every non-empty tag.
    blobs: Vec<(String, String)>,
}

impl FieldValueIndex {
    pub(in crate::app) fn is_ready_for(&self, generation: u64) -> bool {
        self.ready && self.generation == generation
    }

    pub(in crate::app) fn is_building(&self) -> bool {
        self.building.is_some()
    }

    pub(in crate::app) fn mark_building(&mut self, generation: u64) {
        self.building = Some(generation);
    }

    /// The build of `generation` has ended, whatever became of it. Clears
    /// the building mark only if that build is the one marked.
    pub(in crate::app) fn build_ended(&mut self, generation: u64) {
        if self.building == Some(generation) {
            self.building = None;
        }
    }

    /// Install freshly-built blobs from the worker.
    pub(in crate::app) fn install(&mut self, generation: u64, blobs: Vec<(String, String)>) {
        self.generation = generation;
        self.blobs = blobs;
        self.ready = true;
        self.build_ended(generation);
    }

    /// Replace one tag's blob after it was saved: a save bumps no
    /// generation, so without this the index kept answering with the tag's
    /// old values for the rest of the session. An empty blob drops the tag.
    /// Nothing to do while the index is not built.
    pub(in crate::app) fn refresh_tag(&mut self, key: &str, blob: String) {
        if !self.ready {
            return;
        }
        self.blobs.retain(|(existing, _)| existing != key);
        if !blob.is_empty() {
            self.blobs.push((key.to_owned(), blob));
        }
    }

    /// Drop the index (called on source reload). A build in flight stays
    /// marked: it is still running, and clearing its mark let a second full
    /// build start beside it. Its stale result ends it when it lands.
    pub(in crate::app) fn invalidate(&mut self) {
        self.ready = false;
        self.blobs.clear();
    }

    /// Substring query over the cached blobs → (entry key, snippet) pairs, up to
    /// `cap`. `query_lower` must already be lowercased.
    #[cfg(test)]
    pub(in crate::app) fn query(&self, query_lower: &str, cap: usize) -> Vec<(String, String)> {
        self.query_where(query_lower, cap, |_| true)
    }

    /// [`Self::query`] over the keys `keep` accepts. The filter runs before
    /// the cap, so a group filter finds its tags however many others match
    /// first.
    pub(in crate::app) fn query_where(
        &self,
        query_lower: &str,
        cap: usize,
        keep: impl Fn(&str) -> bool,
    ) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (key, blob) in &self.blobs {
            if let Some(byte_pos) = blob.find(query_lower)
                && keep(key)
            {
                out.push((
                    key.clone(),
                    index_snippet(blob, byte_pos, query_lower.len()),
                ));
                if out.len() >= cap {
                    break;
                }
            }
        }
        out
    }
}

/// A short context window around a match for display as a result annotation:
/// up to `PAD` characters either side, found by walking from the match rather
/// than decoding the whole blob for every hit.
fn index_snippet(blob: &str, byte_pos: usize, query_byte_len: usize) -> String {
    const PAD: usize = 24;
    let match_end = (byte_pos + query_byte_len).min(blob.len());
    let start = blob[..byte_pos]
        .char_indices()
        .rev()
        .nth(PAD - 1)
        .map_or(0, |(index, _)| index);
    let end = blob[match_end..]
        .char_indices()
        .nth(PAD)
        .map_or(blob.len(), |(index, _)| match_end + index);
    let mut snippet = String::with_capacity(end - start + 6);
    if start > 0 {
        snippet.push('…');
    }
    snippet.push_str(&blob[start..end]);
    if end < blob.len() {
        snippet.push('…');
    }
    snippet
}

#[cfg(test)]
mod tests {
    //! Unit tests for field-index generation and query limits.
    //! It owns test-only characterization and does not participate in runtime application behavior.

    use super::*;

    #[test]
    fn install_query_and_generation_invalidation() {
        let mut index = FieldValueIndex::default();
        assert!(!index.is_ready_for(1));
        index.install(
            1,
            vec![
                ("a".to_owned(), "weapons · objects\\rifle".to_owned()),
                ("b".to_owned(), "bipeds · masterchief".to_owned()),
            ],
        );
        assert!(index.is_ready_for(1));
        // Wrong generation → treated as not ready.
        assert!(!index.is_ready_for(2));
        let hits = index.query("rifle", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, "a");
        assert!(hits[0].1.contains("rifle"));
        assert_eq!(index.query("chief", 10).len(), 1);
        assert!(index.query("nonexistent", 10).is_empty());
        index.invalidate();
        assert!(!index.is_ready_for(1));
        assert!(index.query("rifle", 10).is_empty());
    }

    /// A source change while a build runs leaves that build marked, so no
    /// second one starts beside it, and its stale end clears only its own
    /// mark: a newer build stays marked and an installed index stays.
    #[test]
    fn a_stale_build_ending_clears_only_its_own_mark() {
        let mut index = FieldValueIndex::default();
        index.mark_building(1);
        index.invalidate();
        assert!(index.is_building(), "the build of generation 1 is still running");
        index.build_ended(1);
        assert!(!index.is_building());
        index.mark_building(2);
        index.build_ended(1);
        assert!(index.is_building(), "a stale end leaves the newer build marked");
        index.install(2, vec![("a".to_owned(), "rifle".to_owned())]);
        index.build_ended(1);
        assert!(index.is_ready_for(2) && !index.query("rifle", 10).is_empty());
    }

    /// A filtered query applies its filter before the cap, so the wanted
    /// tags are found behind any number of others.
    #[test]
    fn a_filtered_query_caps_after_the_filter() {
        let mut index = FieldValueIndex::default();
        let mut blobs: Vec<(String, String)> =
            (0..10).map(|i| (format!("other{i}"), "rifle".to_owned())).collect();
        blobs.push(("wanted".to_owned(), "rifle".to_owned()));
        index.install(1, blobs);
        let hits = index.query_where("rifle", 1, |key| key == "wanted");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, "wanted");
    }

    /// The snippet keeps up to 24 characters either side of the match, on
    /// character boundaries, and marks what it cut.
    #[test]
    fn a_snippet_pads_by_characters() {
        let blob = format!("{}needle{}", "é".repeat(30), "ü".repeat(30));
        let at = blob.find("needle").unwrap();
        let snippet = index_snippet(&blob, at, "needle".len());
        assert_eq!(snippet, format!("…{}needle{}…", "é".repeat(24), "ü".repeat(24)));
        assert_eq!(index_snippet("a needle b", 2, 6), "a needle b");
    }

    /// A saved tag answers with its new values, not the ones indexed before.
    #[test]
    fn a_refreshed_tag_answers_with_its_new_values() {
        let mut index = FieldValueIndex::default();
        index.install(1, vec![("a".to_owned(), "old value".to_owned())]);
        index.refresh_tag("a", "new value".to_owned());
        assert!(index.query("old", 10).is_empty());
        assert_eq!(index.query("new", 10).len(), 1);
        index.refresh_tag("a", String::new());
        assert!(index.query("value", 10).is_empty(), "an empty blob drops the tag");
    }

    #[test]
    fn query_respects_cap() {
        let mut index = FieldValueIndex::default();
        index.install(
            1,
            (0..50)
                .map(|i| (format!("k{i}"), "shared token".to_owned()))
                .collect(),
        );
        assert_eq!(index.query("token", 10).len(), 10);
    }
}
