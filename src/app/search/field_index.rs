//! In-memory cache of every tag's searchable text, so repeat field-value
//! It owns this focused support concern; application workflow coordination and unrelated UI behavior belong elsewhere.
//! searches are instant (no per-query tag reads). Built once per session in the
//! background and invalidated whenever the source changes (generation bump).
//! Not persisted to disk yet — that's a safe follow-up.

#[derive(Default)]
pub(in crate::app) struct FieldValueIndex {
    generation: u64,
    ready: bool,
    building: bool,
    /// (entry key, lowercased searchable blob) for every non-empty tag.
    blobs: Vec<(String, String)>,
}

impl FieldValueIndex {
    pub(in crate::app) fn is_ready_for(&self, generation: u64) -> bool {
        self.ready && self.generation == generation
    }

    pub(in crate::app) fn is_building(&self) -> bool {
        self.building
    }

    pub(in crate::app) fn mark_building(&mut self) {
        self.building = true;
    }

    /// Install freshly-built blobs from the worker.
    pub(in crate::app) fn install(&mut self, generation: u64, blobs: Vec<(String, String)>) {
        self.generation = generation;
        self.blobs = blobs;
        self.ready = true;
        self.building = false;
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

    /// Drop the index (called on source reload).
    pub(in crate::app) fn invalidate(&mut self) {
        self.ready = false;
        self.building = false;
        self.blobs.clear();
    }

    /// Substring query over the cached blobs → (entry key, snippet) pairs, up to
    /// `cap`. `query_lower` must already be lowercased.
    pub(in crate::app) fn query(&self, query_lower: &str, cap: usize) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (key, blob) in &self.blobs {
            if let Some(byte_pos) = blob.find(query_lower) {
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

/// A short context window around a match for display as a result annotation.
fn index_snippet(blob: &str, byte_pos: usize, query_byte_len: usize) -> String {
    const PAD: usize = 24;
    let chars: Vec<char> = blob.chars().collect();
    let char_pos = blob[..byte_pos].chars().count();
    let match_chars = blob[byte_pos..(byte_pos + query_byte_len).min(blob.len())]
        .chars()
        .count();
    let start = char_pos.saturating_sub(PAD);
    let end = (char_pos + match_chars + PAD).min(chars.len());
    let mut snippet: String = chars[start..end].iter().collect();
    if start > 0 {
        snippet.insert(0, '…');
    }
    if end < chars.len() {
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
