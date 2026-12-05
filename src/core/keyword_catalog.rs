//! The keyword catalog: every keyword the user has, in their order, with how
//! each is spelled for display and its colour. One catalog for every game,
//! in its own file beside the per-game sidecars
//! ([`crate::core::keywords`]), which say which tags carry which keyword.
//!
//! Sidecars keep keywords lowercase and match without letter case; the
//! catalog is keyed the same way but keeps the spelling the user typed, so
//! "To Be Deleted" shows as typed. Colours are names here: the app maps each
//! to its light and dark theme colours.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A keyword's colour: one of a fixed set, each with a light and a dark
/// version in the theme. No colour draws as the neutral pill.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum KeywordColour {
    Red,
    Orange,
    Yellow,
    Green,
    Teal,
    Blue,
    Purple,
    Pink,
    Grey,
}

impl KeywordColour {
    pub(crate) const ALL: [KeywordColour; 9] = [
        KeywordColour::Red,
        KeywordColour::Orange,
        KeywordColour::Yellow,
        KeywordColour::Green,
        KeywordColour::Teal,
        KeywordColour::Blue,
        KeywordColour::Purple,
        KeywordColour::Pink,
        KeywordColour::Grey,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            KeywordColour::Red => "Red",
            KeywordColour::Orange => "Orange",
            KeywordColour::Yellow => "Yellow",
            KeywordColour::Green => "Green",
            KeywordColour::Teal => "Teal",
            KeywordColour::Blue => "Blue",
            KeywordColour::Purple => "Purple",
            KeywordColour::Pink => "Pink",
            KeywordColour::Grey => "Grey",
        }
    }
}

/// One keyword: its display spelling and colour.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KeywordInfo {
    pub(crate) name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) colour: Option<KeywordColour>,
}

impl KeywordInfo {
    /// The lowercase form the sidecars store and searches match.
    ///
    /// This allocates -- [`keyword_key`] does, which is where the theme's counter sits.
    /// Nothing on a draw path should call it: comparing in place with [`keywords_match`] is
    /// the same test, and a catalog lookup used to build one of these per entry -- inside
    /// the sort comparator `ordered` uses for rank, per frame, per browser row (the audit's
    /// WP01b-03).
    pub(crate) fn key(&self) -> String {
        keyword_key(&self.name)
    }
}

/// Whether a stored keyword and a typed one name the same keyword.
///
/// Equal to `entry.key() == keyword_key(keyword)` by construction: `keyword_key` trims
/// and applies `to_ascii_lowercase`, which touches only `A–Z` -- exactly what
/// `eq_ignore_ascii_case` compares -- so the in-place test agrees with the allocating one
/// on every input, including text outside ASCII, whose bytes both leave alone.
pub(crate) fn keywords_match(stored: &str, typed: &str) -> bool {
    stored.trim().eq_ignore_ascii_case(typed.trim())
}

// How many times a keyword's lowercase form was built, per thread, under `cfg(test)`
// only: the counters this theme uses so that "no work per frame" can be asserted rather
// than argued.
#[cfg(test)]
thread_local! {
    static KEY_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn keyword_key_builds() -> usize {
    KEY_BUILDS.with(std::cell::Cell::get)
}

/// Counted only under `cfg(test)`; a release build pays nothing for the measurement.
fn note_key_build() {
    #[cfg(test)]
    KEY_BUILDS.with(|builds| builds.set(builds.get() + 1));
}

/// The lowercase form of a keyword, as the sidecars store it.
///
/// This is the one allocation the keyword path makes, so it is the one that is counted
/// under `cfg(test)`: comparing in place with [`keywords_match`], or borrowing a name out
/// of the catalog with [`KeywordCatalog::keyword_names`], builds none of these.
pub(crate) fn keyword_key(keyword: &str) -> String {
    note_key_build();
    keyword.trim().to_ascii_lowercase()
}

#[derive(Default, Serialize, Deserialize)]
struct CatalogFile {
    #[serde(default)]
    keywords: Vec<KeywordInfo>,
}

/// Every keyword, in the user's order; see the module docs.
///
/// The app model holds one behind an `Arc` and hands frames a clone of the `Arc`, which is
/// what the browser's tables need to draw outside the model's borrow: a frame used to copy
/// this whole catalog -- every keyword's name, colour and the removed-key list -- once per
/// frame for that borrow instead (the audit's WP01b-03). `Model::keyword_catalog_mut` is the
/// only way to edit one, so sharing is safe.
#[derive(Default)]
pub(crate) struct KeywordCatalog {
    /// The catalog's file; `None` keeps it in memory only.
    path: Option<PathBuf>,
    entries: Vec<KeywordInfo>,
    /// Changed since it was last written.
    dirty: bool,
    /// Keys removed or renamed away since the last write, so a write doesn't
    /// bring them back from the file.
    removed: Vec<String>,
    /// A problem with the file the user has not been told about yet.
    notice: Option<String>,
    /// The last failed write's message, so a retry that fails the same way
    /// isn't reported again.
    last_failure: Option<String>,
    /// The file could not be read when the catalog loaded (a sharing
    /// violation, say), so its keywords are not in `entries` yet: the next
    /// save reads them first and keeps their order ahead of what was added.
    unmerged: bool,
}

// How many whole catalogs were copied, per thread, under `cfg(test)` only: the counter
// that lets a multi-frame test say "a frame copies nothing" rather than argue it.
#[cfg(test)]
thread_local! {
    static CATALOG_CLONES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn catalog_clones() -> usize {
    CATALOG_CLONES.with(std::cell::Cell::get)
}

/// Counted only under `cfg(test)`; a release build pays nothing for the measurement.
fn note_catalog_clone() {
    #[cfg(test)]
    CATALOG_CLONES.with(|clones| clones.set(clones.get() + 1));
}

impl Clone for KeywordCatalog {
    fn clone(&self) -> Self {
        note_catalog_clone();
        Self {
            path: self.path.clone(),
            entries: self.entries.clone(),
            dirty: self.dirty,
            removed: self.removed.clone(),
            notice: self.notice.clone(),
            last_failure: self.last_failure.clone(),
            unmerged: self.unmerged,
        }
    }
}

impl KeywordCatalog {
    /// The catalog's file in Baboon's data folder.
    pub(crate) fn default_path() -> PathBuf {
        crate::core::storage::data_path("keywords.json")
    }

    /// Load the catalog at `path`; a missing file is an empty catalog. One
    /// that can't be parsed is left alone, and the catalog stays in memory
    /// without writing over it. One that can't be read may only be passing,
    /// so the catalog starts empty but keeps the file, and its first save
    /// reads it again and merges before writing.
    pub(crate) fn load_at(&mut self, path: Option<PathBuf>) {
        self.entries.clear();
        self.removed.clear();
        self.dirty = false;
        self.unmerged = false;
        let mut writable = true;
        if let Some(path) = path.as_deref() {
            match read_catalog(path) {
                Ok(entries) => self.entries = entries,
                Err(CatalogError::Unreadable(error)) => {
                    self.notice = Some(error);
                    self.unmerged = true;
                }
                Err(error) => {
                    self.notice = Some(error.message());
                    writable = false;
                }
            }
        }
        self.path = if writable { path } else { None };
    }

    /// The latest file problem, once; the shell shows it in the status line.
    pub(crate) fn take_notice(&mut self) -> Option<String> {
        self.notice.take()
    }

    /// Whether [`Self::save_if_dirty`] has anything to do, and
    /// [`Self::has_notice`] whether `take_notice` has. Both exist so a caller holding the
    /// catalog behind an `Arc` can read first and only call `Arc::make_mut` when there is
    /// a write: the browser's tables keep a clone of the same `Arc`, so `make_mut` would
    /// otherwise copy the whole catalog every frame the shell's per-frame save runs, which
    /// is the work the `Arc` was added to remove.
    pub(crate) fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub(crate) fn has_notice(&self) -> bool {
        self.notice.is_some()
    }

    pub(crate) fn entries(&self) -> &[KeywordInfo] {
        &self.entries
    }

    /// Every keyword as the user spelled it, borrowed: enough to ask whether one of them
    /// matches what is being typed, which is what a frame does, without building a
    /// lowercase key per entry to do it.
    pub(crate) fn keyword_names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|entry| entry.name.as_str())
    }

    pub(crate) fn position(&self, keyword: &str) -> Option<usize> {
        self.entries.iter().position(|entry| keywords_match(&entry.name, keyword))
    }

    pub(crate) fn get(&self, keyword: &str) -> Option<&KeywordInfo> {
        self.position(keyword).map(|index| &self.entries[index])
    }

    /// How `keyword` is shown: its catalog spelling, or as stored.
    pub(crate) fn display<'a>(&'a self, keyword: &'a str) -> &'a str {
        self.get(keyword).map_or(keyword, |entry| entry.name.as_str())
    }

    pub(crate) fn colour(&self, keyword: &str) -> Option<KeywordColour> {
        self.get(keyword).and_then(|entry| entry.colour)
    }

    /// Add `keyword` at the end, spelled as given, unless it is already
    /// there. True when it was added.
    pub(crate) fn ensure(&mut self, keyword: &str) -> bool {
        let name = keyword.trim();
        if name.is_empty() || self.position(name).is_some() {
            return false;
        }
        let key = keyword_key(name);
        self.removed.retain(|removed| *removed != key);
        self.entries.push(KeywordInfo { name: name.to_owned(), colour: None });
        self.dirty = true;
        true
    }

    /// [`Self::ensure`] each of `keywords`, in alphabetical order so keywords
    /// found in a sidecar join the end in a stable order.
    pub(crate) fn ensure_all<'a>(&mut self, keywords: impl IntoIterator<Item = &'a str>) {
        let mut keywords: Vec<&str> = keywords.into_iter().collect();
        keywords.sort_unstable();
        for keyword in keywords {
            self.ensure(keyword);
        }
    }

    pub(crate) fn set_colour(&mut self, keyword: &str, colour: Option<KeywordColour>) {
        if let Some(index) = self.position(keyword)
            && self.entries[index].colour != colour
        {
            self.entries[index].colour = colour;
            self.dirty = true;
        }
    }

    /// Move the keyword at `from` so it lands at `to` in the new order.
    pub(crate) fn move_to(&mut self, from: usize, to: usize) {
        if from >= self.entries.len() || from == to {
            return;
        }
        let entry = self.entries.remove(from);
        let to = to.min(self.entries.len());
        self.entries.insert(to, entry);
        self.dirty = true;
    }

    /// Rename `old` to `new`. When `new` is another keyword already in the
    /// catalog, `old` folds into it, keeping that one's spelling, colour and
    /// place; true then. A rename that only changes letter case respells it.
    pub(crate) fn rename(&mut self, old: &str, new: &str) -> bool {
        let new = new.trim();
        let Some(from) = self.position(old) else {
            self.ensure(new);
            return false;
        };
        if new.is_empty() {
            return false;
        }
        match self.position(new) {
            Some(into) if into != from => {
                let gone = self.entries.remove(from);
                self.removed.push(gone.key());
                self.dirty = true;
                true
            }
            _ => {
                if self.entries[from].name != new {
                    let old_key = self.entries[from].key();
                    if old_key != keyword_key(new) {
                        self.removed.push(old_key);
                    }
                    new.clone_into(&mut self.entries[from].name);
                    self.dirty = true;
                }
                false
            }
        }
    }

    pub(crate) fn remove(&mut self, keyword: &str) {
        if let Some(index) = self.position(keyword) {
            let gone = self.entries.remove(index);
            self.removed.push(gone.key());
            self.dirty = true;
        }
    }

    fn forgotten(&self, entry: &KeywordInfo) -> bool {
        self.removed.iter().any(|key| keywords_match(key, &entry.name))
    }

    /// Where `keyword` sorts: its place in the catalog, or after all of them.
    pub(crate) fn rank(&self, keyword: &str) -> usize {
        self.position(keyword).unwrap_or(usize::MAX)
    }

    /// `keywords` in catalog order; any the catalog lacks follow, A–Z.
    pub(crate) fn ordered(&self, keywords: &[String]) -> Vec<String> {
        self.ordered_borrowed(keywords).into_iter().map(str::to_owned).collect()
    }

    /// [`Self::ordered`], borrowing the keywords rather than copying them:
    /// the tag pane's keyword bar orders them every frame.
    pub(crate) fn ordered_borrowed<'a>(&self, keywords: &'a [String]) -> Vec<&'a str> {
        // Each keyword's rank (a walk of the catalog) is looked up once, not
        // once per comparison.
        let mut ranked: Vec<(usize, &str)> = keywords.iter().map(|keyword| (self.rank(keyword), keyword.as_str())).collect();
        ranked.sort_unstable();
        ranked.into_iter().map(|(_, keyword)| keyword).collect()
    }

    /// Write the catalog if it changed. Keywords another Baboon wrote to the
    /// file since this one loaded it are kept, at the end.
    pub(crate) fn save_if_dirty(&mut self) {
        if !self.dirty {
            return;
        }
        let Some(path) = self.path.clone() else {
            self.dirty = false;
            return;
        };
        match read_catalog(&path) {
            Ok(on_disk) if self.unmerged => {
                // Never read before: the file's keywords come first, in its
                // order, and what was added since follows.
                let added = std::mem::take(&mut self.entries);
                self.entries = on_disk.into_iter().filter(|entry| !self.forgotten(entry)).collect();
                for entry in added {
                    match self.position(&entry.name) {
                        Some(index) => self.entries[index] = entry,
                        None => self.entries.push(entry),
                    }
                }
                self.unmerged = false;
            }
            Ok(on_disk) => {
                for entry in on_disk {
                    if self.position(&entry.name).is_none() && !self.forgotten(&entry) {
                        self.entries.push(entry);
                    }
                }
            }
            // Possibly passing: keep the changes and try again later rather
            // than write over a file whose keywords this one never merged.
            Err(CatalogError::Unreadable(error)) => {
                self.note_failure(format!("Keywords not saved: {error}"));
                return;
            }
            // Broken since it loaded (another Baboon's crash, a hand edit):
            // kept aside rather than written over, as the sidecars are.
            Err(CatalogError::Unparseable(error)) => match crate::core::keywords::set_aside(&path) {
                Ok(kept) => {
                    self.notice = Some(format!("{error}; it was kept as {} and a new one started.", kept.display()));
                }
                Err(move_error) => {
                    self.note_failure(format!("Keywords not saved: {error}, and it could not be moved aside ({move_error})."));
                    return;
                }
            },
        }
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let file = CatalogFile { keywords: self.entries.clone() };
        let result = serde_json::to_string_pretty(&file)
            .map_err(|error| error.to_string())
            .and_then(|text| crate::core::keywords::write_atomic(&path, &text));
        match result {
            Ok(()) => {
                self.dirty = false;
                self.removed.clear();
                self.last_failure = None;
            }
            // Possibly passing (a sharing violation, say): the changes stay
            // unsaved and are tried again later, telling the user once.
            Err(error) => self.note_failure(format!("Keywords not saved to {}: {error}", path.display())),
        }
    }

    /// Tell the user about a failed save, unless it failed the same way last time.
    fn note_failure(&mut self, message: String) {
        if self.last_failure.as_deref() != Some(message.as_str()) {
            self.notice = Some(message.clone());
            self.last_failure = Some(message);
        }
    }
}

/// Why the catalog's file couldn't be read: worth retrying, or broken.
enum CatalogError {
    Unreadable(String),
    Unparseable(String),
}

impl CatalogError {
    fn message(self) -> String {
        match self {
            Self::Unreadable(message) | Self::Unparseable(message) => message,
        }
    }
}

/// The catalog at `path`; a missing file is empty, not an error.
fn read_catalog(path: &Path) -> Result<Vec<KeywordInfo>, CatalogError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(CatalogError::Unreadable(format!(
                "Could not read the keyword list {}: {error}",
                path.display()
            )));
        }
    };
    serde_json::from_str::<CatalogFile>(&text).map(|file| file.keywords).map_err(|error| {
        CatalogError::Unparseable(format!("Could not parse the keyword list {}: {error}", path.display()))
    })
}

#[cfg(test)]
mod tests {
    //! Unit tests for the keyword catalog's order, spelling, colours and file.

    use super::*;
    use crate::core::test_kits::unique_temp_dir;

    fn names(catalog: &KeywordCatalog) -> Vec<&str> {
        catalog.entries().iter().map(|entry| entry.name.as_str()).collect()
    }

    #[test]
    fn a_catalog_broken_after_it_loaded_is_set_aside_rather_than_written_over() {
        let dir = unique_temp_dir("keyword-catalog-broken");
        let path = dir.join("keywords.json");
        let mut catalog = KeywordCatalog::default();
        catalog.load_at(Some(path.clone()));
        catalog.ensure("rock");
        std::fs::write(&path, "not json").unwrap();
        catalog.save_if_dirty();
        let kept = dir.join("keywords.json.unreadable");
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "not json", "the broken file is kept");
        assert!(catalog.take_notice().is_some());
        assert!(!catalog.is_dirty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Keywords keep their spelling, sort in the user's order, and a
    /// keyword the list lacks follows them.
    /// A catalog lookup matches entries in place. `ordered` sorts by `rank`, which is a
    /// lookup, so the old form built the lowercase form of every catalog entry once per
    /// comparison -- the browser asks per visible row with keywords, per frame
    /// (WP01b-03).
    #[test]
    fn a_keyword_lookup_builds_no_keys() {
        let mut catalog = KeywordCatalog::default();
        for name in ["brute", "Mule_Wrap", "grunt", "elite_engineer"] {
            catalog.ensure(name);
        }
        let keywords: Vec<String> = ["grunt", "mule_wrap", "brute", "hunter"]
            .into_iter()
            .map(str::to_owned)
            .collect();

        let before = keyword_key_builds();
        for _ in 0..20 {
            assert_eq!(
                catalog.ordered(&keywords),
                ["brute", "mule_wrap", "grunt", "hunter"],
                "in catalog order, then anything unknown A-Z; `ordered` sorts the names it                  was handed"
            );
            assert_eq!(catalog.display("  GRUNT "), "grunt", "the catalog's spelling");
            assert_eq!(catalog.rank("HUNTER"), usize::MAX, "unknown sorts last");
            assert!(catalog.colour("elite_engineer").is_none());
        }
        assert_eq!(
            keyword_key_builds(),
            before,
            "twenty frames of ordering and reading built {} lowercase keys",
            keyword_key_builds() - before
        );

        // The lowercase form is still what the sidecars store, and is still built where
        // that is the point: a removal has to remember it.
        assert!(!catalog.ensure("grunt"), "already there, in another spelling");
        catalog.remove("brute");
        assert_eq!(
            keyword_key_builds(),
            before + 1,
            "the mutation path stopped recording the stored key"
        );
        assert!(
            catalog.forgotten(&KeywordInfo { name: "brute".to_owned(), colour: None }),
            "and a removed keyword is still forgotten"
        );
        // A lookup after the mutation is still allocation-free, and the order moved with
        // the removal.
        let fresh = keyword_key_builds();
        assert_eq!(catalog.position(" GRUNT "), Some(1));
        assert_eq!(keyword_key_builds(), fresh, "lookups started allocating keys again");
    }

    #[test]
    fn keywords_show_as_spelled_and_sort_in_the_users_order() {
        let mut catalog = KeywordCatalog::default();
        assert!(catalog.ensure("To Be Deleted"));
        assert!(catalog.ensure("WIP"));
        assert!(!catalog.ensure("wip"), "letter case aside, it's there");
        catalog.ensure_all(["zeta", "alpha"]);
        assert_eq!(names(&catalog), ["To Be Deleted", "WIP", "alpha", "zeta"]);
        assert_eq!(catalog.display("to be deleted"), "To Be Deleted");
        assert_eq!(catalog.display("unknown"), "unknown");
        catalog.move_to(1, 0);
        let keywords = ["zeta", "unknown", "to be deleted", "wip"].map(str::to_owned);
        assert_eq!(catalog.ordered(&keywords), ["wip", "to be deleted", "zeta", "unknown"]);
        assert_eq!(catalog.ordered_borrowed(&keywords), ["wip", "to be deleted", "zeta", "unknown"]);
        catalog.move_to(0, 9);
        assert_eq!(names(&catalog), ["To Be Deleted", "alpha", "zeta", "WIP"]);
    }

    /// A rename to another keyword folds into it; one that only changes
    /// letter case respells it; colours stay with their keyword.
    #[test]
    fn renames_respell_or_merge_and_colours_follow() {
        let mut catalog = KeywordCatalog::default();
        catalog.ensure_all(["brute", "brutes"]);
        catalog.set_colour("brute", Some(KeywordColour::Red));
        assert!(!catalog.rename("brute", "Brute"));
        assert_eq!(catalog.colour("brute"), Some(KeywordColour::Red));
        assert!(catalog.rename("brutes", "BRUTE"), "merged");
        assert_eq!(names(&catalog), ["Brute"]);
        catalog.remove("brute");
        assert!(catalog.entries().is_empty());
    }

    /// The file keeps order, spelling and colour; a write keeps keywords
    /// another Baboon added since, but not ones removed here.
    #[test]
    fn the_file_round_trips_and_keeps_another_baboons_keywords() {
        let dir = unique_temp_dir("keyword_catalog");
        let path = dir.join("keywords.json");
        let mut catalog = KeywordCatalog::default();
        catalog.load_at(Some(path.clone()));
        catalog.ensure_all(["wip", "old"]);
        catalog.set_colour("wip", Some(KeywordColour::Orange));
        catalog.save_if_dirty();

        let mut other = KeywordCatalog::default();
        other.load_at(Some(path.clone()));
        assert_eq!(names(&other), ["old", "wip"]);
        assert_eq!(other.colour("WIP"), Some(KeywordColour::Orange));
        other.ensure("Ready");
        other.save_if_dirty();

        catalog.remove("old");
        catalog.save_if_dirty();
        let mut reread = KeywordCatalog::default();
        reread.load_at(Some(path));
        assert_eq!(names(&reread), ["wip", "Ready"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A file that can't be parsed is left as it is, not written over.
    #[test]
    fn an_unparseable_file_is_not_written_over() {
        let dir = unique_temp_dir("keyword_catalog_bad");
        let path = dir.join("keywords.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "not json").unwrap();
        let mut catalog = KeywordCatalog::default();
        catalog.load_at(Some(path.clone()));
        assert!(catalog.take_notice().is_some());
        catalog.ensure("wip");
        catalog.save_if_dirty();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A file that can't be read when the catalog loads (a passing sharing
    /// violation) is still the catalog's: the first save reads it again and
    /// keeps its keywords, rather than every change being dropped.
    #[test]
    fn an_unreadable_file_is_merged_on_the_next_save_not_abandoned() {
        let dir = unique_temp_dir("keyword_catalog_unreadable");
        let path = dir.join("keywords.json");
        // A folder where the file should be reads as an error, not as missing.
        std::fs::create_dir_all(&path).unwrap();
        let mut catalog = KeywordCatalog::default();
        catalog.load_at(Some(path.clone()));
        assert!(catalog.take_notice().is_some());
        std::fs::remove_dir_all(&path).unwrap();
        let mut earlier = KeywordCatalog::default();
        earlier.load_at(Some(path.clone()));
        earlier.ensure("first");
        earlier.ensure("second");
        earlier.save_if_dirty();
        catalog.ensure("wip");
        catalog.save_if_dirty();
        assert!(!catalog.is_dirty());
        assert_eq!(names(&catalog), ["first", "second", "wip"]);
        let mut reread = KeywordCatalog::default();
        reread.load_at(Some(path));
        assert_eq!(names(&reread), ["first", "second", "wip"]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
