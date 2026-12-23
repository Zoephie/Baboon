//! The field values of a kit's tags, by tag key: what searches over a whole kit
//! and the listings are answered from.
//!
//! A tag is known or unknown. A changed file makes its own tag unknown and no
//! other; the next search reads the unknown ones and nothing else. The text of
//! a loose kit is in the index database ([`super::index`]) once it is saved
//! there; every other text is held here, deflated.

use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use memchr::memmem::Finder;

use super::TagEntry;
use super::index::SavedTexts;
use super::rows::{KnownText, TagFacts, TagValues, has_values, ordered_pass, text_is_searched};

/// The values half of a kit's rows. Nothing ever drops the whole table but
/// another source.
#[derive(Default)]
pub struct KitValues {
    /// Shared with the snapshots; a change made while one is alive copies the
    /// table, not the rows.
    rows: Arc<HashMap<Arc<str>, Arc<TagValues>>>,
    /// Tags that did not read, since their last good read.
    unreadable: HashSet<Arc<str>>,
    lost: LostTexts,
}

/// Tags whose text a search did not find in the index database, though their
/// row is there: they count as unknown, so that they are read again rather
/// than missed by every later search. Shared, because it is the search on a
/// worker that finds out.
type LostTexts = Arc<Mutex<HashMap<Arc<str>, Weak<TagValues>>>>;

/// What a worker takes along: a few counts per clone.
#[derive(Clone)]
pub struct KitValuesSnapshot {
    rows: Arc<HashMap<Arc<str>, Arc<TagValues>>>,
    lost: LostTexts,
    /// Connections to the index database that nobody uses at the moment: one
    /// is opened for each thread that asks at the same time.
    readers: Arc<Mutex<Vec<SavedTexts>>>,
}

impl KitValues {
    /// Every listed tag that has values is known.
    pub fn is_complete(&self, entries: &[TagEntry]) -> bool {
        self.unknown(entries).next().is_none()
    }

    /// The listed tags whose values have to be read, in list order. One that
    /// did not read stays unknown: a row without values would hide it from
    /// every later search.
    pub fn unknown<'a>(&'a self, entries: &'a [TagEntry]) -> impl Iterator<Item = &'a TagEntry> {
        let lost = self.lost.lock().unwrap_or_else(PoisonError::into_inner).clone();
        entries.iter().filter(move |entry| {
            has_values(entry.group_tag) && self.rows.get(entry.key.as_str()).is_none_or(|row| {
                lost.get(entry.key.as_str()).and_then(Weak::upgrade).is_some_and(|old| Arc::ptr_eq(row, &old))
            })
        })
    }

    /// Install the persisted starting rows without replacing any already
    /// supplied by this session or resurrecting a row invalidated meanwhile.
    pub(crate) fn inherit_saved(&mut self, mut saved: Self, changed: &HashSet<String>) {
        let rows = Arc::make_mut(&mut saved.rows);
        for key in changed {
            rows.remove(key.as_str());
        }
        rows.extend(self.rows.iter().map(|(key, row)| (Arc::clone(key), Arc::clone(row))));
        self.rows = saved.rows;
    }

    pub fn set(&mut self, key: &str, values: TagValues) {
        self.set_shared(key.into(), values);
    }

    pub(crate) fn set_shared(&mut self, key: Arc<str>, values: TagValues) {
        self.unmark(&key);
        Arc::make_mut(&mut self.rows).insert(key, Arc::new(values));
    }

    /// Changed on disk: read again at the next search.
    pub fn forget(&mut self, key: &str) {
        self.unmark(key);
        // Asked first: taking out what is not there must not copy the table.
        if self.rows.contains_key(key) {
            Arc::make_mut(&mut self.rows).remove(key);
        }
    }

    /// The tag has left the kit.
    pub fn remove(&mut self, key: &str) {
        self.forget(key);
    }

    /// The tag has another key. A text that is in the index database is there
    /// under the old one, so such a tag is unknown under its new key.
    pub fn rename(&mut self, old: &str, new: &str) {
        if old == new {
            return;
        }
        let values = self.rows.get(old).cloned();
        self.forget(old);
        self.forget(new);
        if let Some(values) = values
            && values.text.is_read()
            && !values.text.is_saved()
        {
            Arc::make_mut(&mut self.rows).insert(new.into(), values);
        }
    }

    pub fn facts(&self, key: &str) -> Option<&TagFacts> {
        self.rows.get(key).map(|values| &values.facts)
    }

    /// Notes a tag that did not read, for "N tags could not be read".
    pub fn note_unreadable(&mut self, key: &str) {
        self.unreadable.insert(key.into());
    }

    pub fn unreadable(&self) -> usize {
        self.unreadable.len()
    }

    pub fn snapshot(&self) -> KitValuesSnapshot {
        KitValuesSnapshot {
            rows: Arc::clone(&self.rows),
            lost: Arc::clone(&self.lost),
            readers: Arc::default(),
        }
    }

    /// Takes back what was noted about an earlier read of `key`.
    fn unmark(&mut self, key: &str) {
        self.unreadable.remove(key);
        self.lost.lock().unwrap_or_else(PoisonError::into_inner).remove(key);
    }
}

impl KitValuesSnapshot {
    /// Tags whose text holds `query` (already lower case), in the order of
    /// `entries`, at most `cap`, each with its snippet: positions in
    /// `entries`. `keep` is asked before the cap counts, so a group filter
    /// finds its tags however many others match first.
    ///
    /// Several threads; for a loose kit the text comes from the database,
    /// which numbers its tags in list order, so it is read as one stream.
    /// Worker only.
    pub fn search(
        &self,
        entries: &[TagEntry],
        query: &str,
        cap: usize,
        keep: &(dyn Fn(&TagEntry) -> bool + Sync),
        stop: &AtomicBool,
    ) -> Vec<(usize, String)> {
        let mut found = Vec::new();
        if cap == 0 {
            return found;
        }
        let known: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                // One that was read and holds nothing has no text to look for.
                text_is_searched(entry.group_tag, None)
                    && self
                        .rows
                        .get(entry.key.as_str())
                        .is_some_and(|values| !values.text.is_read() || !values.text.is_empty())
            })
            .map(|(at, _)| at)
            .collect();
        let finder = Finder::new(query);
        const BATCH: usize = 64;
        let hits = |batch: usize| {
            let start = batch * BATCH;
            let end = (start + BATCH).min(known.len());
            let mut texts = Vec::new();
            let mut requested = Vec::new();
            for &at in &known[start..end] {
                let entry = &entries[at];
                if !keep(entry) {
                    continue;
                }
                let Some(row) = self.rows.get(entry.key.as_str()) else { continue };
                let text = row.text.look();
                if matches!(text, KnownText::Elsewhere)
                    && let Some(key) = row.text.saved_key()
                {
                    requested.push((at, key));
                }
                texts.push((at, row, text));
            }
            let mut saved = if requested.is_empty() { HashMap::new() } else {
                self.read_index(|reader| reader.texts(&requested)).unwrap_or_default()
            };
            texts.into_iter().filter_map(|(at, row, text)| {
                let text = match text {
                    KnownText::Elsewhere => self.resolve_saved(&entries[at].key, row, saved.remove(&at))?,
                    KnownText::Text(text) => text,
                    KnownText::NotSearched => return None,
                };
                let start = finder.find(text.as_bytes())?;
                Some((at, index_snippet(&text, start, query.len())))
            }).collect::<Vec<_>>()
        };
        ordered_pass(known.len().div_ceil(BATCH), stop, &|_, _| {}, &hits, &mut |_, batch| {
            found.extend(batch.into_iter().take(cap - found.len()));
            if found.len() >= cap { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
        });
        found
    }

    /// `Some(false)`: this tag's text is known and does not hold `query`
    /// (already lower case). `None`: unknown, open the tag; also for a group
    /// whose text is not kept.
    pub fn may_contain(&self, key: &str, query: &str) -> Option<bool> {
        self.text(key).map(|text| text.contains(query))
    }

    /// The text of the tag `key`, if it is known.
    fn text(&self, key: &str) -> Option<String> {
        let row = self.rows.get(key)?;
        match row.text.look() {
            KnownText::Text(text) => Some(text),
            KnownText::NotSearched => None,
            KnownText::Elsewhere => {
                let saved = row.text.saved_key().and_then(|key| self.read_index(|reader| reader.text(&key)));
                self.resolve_saved(key, row, saved)
            }
        }
    }

    fn resolve_saved(&self, key: &str, row: &Arc<TagValues>, saved: Option<KnownText>) -> Option<String> {
        match saved {
            Some(KnownText::Text(text)) => Some(text),
            Some(KnownText::NotSearched | KnownText::Elsewhere) => None,
            None => {
                self.lost.lock().unwrap_or_else(PoisonError::into_inner).insert(key.into(), Arc::downgrade(row));
                None
            }
        }
    }

    fn read_index<T>(&self, read: impl FnOnce(&SavedTexts) -> Option<T>) -> Option<T> {
        let free = self.readers.lock().unwrap_or_else(PoisonError::into_inner).pop();
        let reader = match free {
            Some(reader) => reader,
            None => SavedTexts::open().ok()?,
        };
        let result = read(&reader);
        self.readers.lock().unwrap_or_else(PoisonError::into_inner).push(reader);
        result
    }
}

/// A short context window around a match for display as a result annotation:
/// up to `PAD` characters either side, found by walking from the match rather
/// than decoding the whole text for every hit.
fn index_snippet(text: &str, byte_pos: usize, query_byte_len: usize) -> String {
    const PAD: usize = 24;
    let match_end = (byte_pos + query_byte_len).min(text.len());
    let start = text[..byte_pos]
        .char_indices()
        .rev()
        .nth(PAD - 1)
        .map_or(0, |(index, _)| index);
    let end = text[match_end..]
        .char_indices()
        .nth(PAD)
        .map_or(text.len(), |(index, _)| match_end + index);
    let mut snippet = String::with_capacity(end - start + 6);
    if start > 0 {
        snippet.push('…');
    }
    snippet.push_str(&text[start..end]);
    if end < text.len() {
        snippet.push('…');
    }
    snippet
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::source::TagEntryLocation;
    use crate::core::source::rows::DeflatedText;

    fn entry(key: &str, group: [u8; 4]) -> TagEntry {
        let group_tag = u32::from_be_bytes(group);
        TagEntry {
            key: key.to_owned(),
            display_path: key.to_owned(),
            group_tag,
            group_name: None,
            location: TagEntryLocation::Monolithic { name: key.to_owned(), group_tag },
        }
    }

    fn text(text: &str) -> TagValues {
        TagValues { text: DeflatedText::of(text), facts: TagFacts::None }
    }

    fn search(values: &KitValues, entries: &[TagEntry], query: &str, cap: usize) -> Vec<(usize, String)> {
        values.snapshot().search(entries, query, cap, &|_| true, &AtomicBool::new(false))
    }

    /// A change of one tag leaves the others known, and a snapshot keeps
    /// answering from what it was taken of.
    #[test]
    fn a_change_of_one_tag_leaves_the_others_known() {
        let entries = [entry("a", *b"weap"), entry("b", *b"bipd"), entry("c", *b"bitm"), entry("d", *b"snd!")];
        let mut values = KitValues::default();
        let unknown = |values: &KitValues| values.unknown(&entries).map(|entry| entry.key.clone()).collect::<Vec<_>>();
        assert_eq!(unknown(&values), ["a", "b", "d"], "a bitmap has no values");

        values.set("a", text("old value"));
        values.set("b", text(""));
        values.note_unreadable("d");
        assert_eq!(unknown(&values), ["d"], "a tag that did not read stays unknown");
        assert_eq!(values.unreadable(), 1);
        values.set("d", TagValues { facts: TagFacts::Sound { class: "ui".into(), compression: String::new() }, ..Default::default() });
        assert!(values.is_complete(&entries));
        assert_eq!(values.unreadable(), 0);
        assert!(matches!(values.facts("d"), Some(TagFacts::Sound { class, .. }) if class == "ui"));

        let before = values.snapshot();
        values.set("a", text("new value"));
        assert_eq!(before.may_contain("a", "old"), Some(true));
        assert_eq!(values.snapshot().may_contain("a", "old"), Some(false));
        assert_eq!(values.snapshot().may_contain("b", "old"), Some(false), "read, and empty");
        assert_eq!(values.snapshot().may_contain("nobody", "old"), None);

        values.rename("a", "e");
        assert!(values.facts("a").is_none());
        assert_eq!(values.snapshot().may_contain("e", "new"), Some(true));
        values.forget("b");
        assert_eq!(unknown(&values), ["a", "b"]);
    }

    /// Hits come in the order of the entries, and the filter counts before
    /// the cap: the wanted tag is found behind any number of others.
    #[test]
    fn a_search_answers_in_list_order_and_caps_after_the_filter() {
        let entries: Vec<TagEntry> = (0..50).map(|i| entry(&format!("k{i}"), *b"weap")).collect();
        let mut values = KitValues::default();
        for entry in entries.iter().rev() {
            values.set(&entry.key, text("shared token"));
        }
        let hits = search(&values, &entries, "token", 10);
        assert_eq!(hits.iter().map(|(at, _)| *at).collect::<Vec<_>>(), (0..10).collect::<Vec<_>>());
        assert!(search(&values, &entries, "nothing", 10).is_empty());

        let last = values.snapshot().search(&entries, "token", 1, &|entry| entry.key == "k49", &AtomicBool::new(false));
        assert_eq!(last, [(49, "shared token".to_owned())]);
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
}
