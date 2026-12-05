//! User keyword tags, stored in a per-game sidecar JSON (outside the tag
//! binaries). Keyed by tag entry key → sorted, unique, lowercased keywords.
//! Loose folders carry keywords too, under their folder keys
//! ([`crate::core::tag_key::folder_entry_key`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::core::keyword_catalog::{keyword_key, keywords_match};
use crate::core::tag_key::key_identity;

/// Whether the keyword form of `stored` contains `typed`, where `typed` is already what
/// [`crate::core::keyword_catalog::keyword_key`] would make of it and `stored` may be
/// spelled any way the user typed it. Equal to `keyword_key(stored).contains(typed)`:
/// `to_ascii_lowercase` touches only `A-Z`, which is exactly what this folds byte for byte,
/// and a needle taken from well-formed text cannot line up with a run of bytes that starts
/// inside another character, so the scan cannot find what `contains` would miss.
fn folded_contains(stored: &str, typed: &str) -> bool {
    let stored = stored.trim().as_bytes();
    if typed.is_empty() {
        return true;
    }
    let typed = typed.as_bytes();
    stored.len() >= typed.len()
        && (0..=stored.len() - typed.len()).any(|at| {
            stored[at..at + typed.len()]
                .iter()
                .zip(typed)
                .all(|(found, want)| found.eq_ignore_ascii_case(want))
        })
}

/// `by_tag` keyed by [`key_identity`], each list the union of every spelling.
fn by_identity(by_tag: &BTreeMap<String, Vec<String>>) -> BTreeMap<String, Vec<String>> {
    let mut merged: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (key, keywords) in by_tag {
        let list = merged.entry(key_identity(key)).or_default();
        for keyword in keywords {
            if !list.contains(keyword) {
                list.push(keyword.clone());
            }
        }
    }
    for list in merged.values_mut() {
        list.sort();
    }
    merged
}

/// A tag's or folder's keywords in a map from [`KeywordStore::snapshot`],
/// however its key is spelled.
pub(crate) fn keywords_in<'a>(map: &'a BTreeMap<String, Vec<String>>, key: &str) -> &'a [String] {
    if map.is_empty() {
        return &[];
    }
    map.get(&key_identity(key)).map(Vec::as_slice).unwrap_or(&[])
}

/// Whether `key` (as [`key_identity`] has it) is a loose tag or folder under
/// `root`, or, with no root, any other kind of key.
fn key_is_in_kit(identity: &str, root: Option<&str>) -> bool {
    let path = identity
        .strip_prefix("file:")
        .or_else(|| identity.strip_prefix(crate::core::tag_key::FOLDER_KEY_PREFIX));
    match (path, root) {
        (Some(path), Some(root)) => {
            crate::core::tag_path::is_within(path, root)
        }
        (Some(_), None) => false,
        (None, root) => root.is_none(),
    }
}

/// One kit's view of its game's keyword sidecar.
///
/// Every kit of a game shares the one sidecar, and several can be open at
/// once (kits sharing a root, or two copies of a kit). So a save writes only
/// the tags this kit changed over what is on disk now, rather than the whole
/// map as this kit loaded it, which dropped every other kit's changes made
/// since.
#[derive(Default)]
pub(crate) struct KeywordStore {
    /// The game's sidecar file; `None` for a source with no game.
    path: Option<std::path::PathBuf>,
    /// Shared, so a background search reads a snapshot while edits copy on
    /// write (see [`Self::snapshot`]).
    by_tag: Arc<BTreeMap<String, Vec<String>>>,
    /// `by_tag` keyed by [`key_identity`] instead, each list the union of
    /// every spelling of that key: what lookups and counts read. A tag's key
    /// can be spelled with either separator depending on how it was reached,
    /// so one tag can sit in the sidecar under two spellings, or under one
    /// its key today doesn't use.
    by_identity: Arc<BTreeMap<String, Vec<String>>>,
    /// Tag keys whose keywords this kit changed since it last saved.
    touched: BTreeSet<String>,
    /// A problem with the sidecar the user has not been told about yet.
    notice: Option<String>,
    /// The last save failure the user was told about. The shell takes
    /// `notice` every frame, so telling only once has to compare with this.
    last_failure: Option<String>,
    /// When a failed save may next touch the disk, so a failing disk isn't
    /// hit on every frame.
    retry_at: Option<std::time::Instant>,
}

/// How long a failed keyword save waits before trying the disk again.
const SAVE_RETRY: std::time::Duration = std::time::Duration::from_secs(2);

impl KeywordStore {
    /// Load the sidecar for `game` (clears state for `None` / non-folder sources).
    pub(crate) fn load_for_game(&mut self, game: Option<&str>) {
        self.load_at(game.map(crate::core::source::keywords_path));
    }

    /// Load the sidecar at `path`; `None` leaves the store empty.
    pub(crate) fn load_at(&mut self, path: Option<std::path::PathBuf>) {
        self.touched.clear();
        self.by_tag = Arc::new(match path.as_deref().map(read_sidecar) {
            Some(Ok(by_tag)) => by_tag,
            Some(Err(error)) => {
                self.notice = Some(error.message());
                BTreeMap::new()
            }
            None => BTreeMap::new(),
        });
        self.reindex();
        self.path = path;
    }

    fn reindex(&mut self) {
        self.by_identity = Arc::new(by_identity(&self.by_tag));
    }

    /// The stored spellings of `tag_key`.
    fn spellings(&self, tag_key: &str) -> Vec<String> {
        let identity = key_identity(tag_key);
        self.by_tag
            .keys()
            .filter(|key| key_identity(key) == identity)
            .cloned()
            .collect()
    }

    /// Every stored key, under the identity it compares by: one pass over
    /// the sidecar for a whole batch, instead of one per tag.
    fn spellings_index(&self) -> std::collections::HashMap<String, Vec<String>> {
        let mut index: std::collections::HashMap<String, Vec<String>> = Default::default();
        for key in self.by_tag.keys() {
            index.entry(key_identity(key)).or_default().push(key.clone());
        }
        index
    }

    /// The latest sidecar problem, once; the shell shows it in the status line.
    pub(crate) fn take_notice(&mut self) -> Option<String> {
        self.notice.take()
    }

    /// A tag's or folder's keywords, however its key is spelled.
    pub(crate) fn keywords(&self, tag_key: &str) -> &[String] {
        keywords_in(&self.by_identity, tag_key)
    }

    /// Every tag's keywords, shared: what a search started now reads, unchanged
    /// by edits made while it runs. The same snapshot until something changes.
    /// Keyed by [`key_identity`]: read it with [`keywords_in`].
    pub(crate) fn snapshot(&self) -> Arc<BTreeMap<String, Vec<String>>> {
        Arc::clone(&self.by_identity)
    }

    pub(crate) fn add(&mut self, tag_key: &str, keyword: &str) {
        let keyword = keyword.trim().to_ascii_lowercase();
        if keyword.is_empty() || self.keywords(tag_key).contains(&keyword) {
            return;
        }
        let list = Arc::make_mut(&mut self.by_tag)
            .entry(tag_key.to_owned())
            .or_default();
        if !list.iter().any(|existing| existing == &keyword) {
            list.push(keyword);
            list.sort();
            self.touched.insert(tag_key.to_owned());
        }
        self.reindex();
    }

    /// Takes `keyword` off the tag under every spelling of its key.
    pub(crate) fn remove(&mut self, tag_key: &str, keyword: &str) {
        // Stored keywords are trimmed and lowercase, as `add` makes them.
        let keyword = keyword_key(keyword);
        let keyword = keyword.as_str();
        if !self.keywords(tag_key).iter().any(|existing| existing == keyword) {
            return;
        }
        for key in self.spellings(tag_key) {
            let by_tag = Arc::make_mut(&mut self.by_tag);
            if let Some(list) = by_tag.get_mut(&key) {
                let before = list.len();
                list.retain(|existing| existing != keyword);
                let changed = list.len() != before;
                if list.is_empty() {
                    by_tag.remove(&key);
                }
                if changed {
                    self.touched.insert(key);
                }
            }
        }
        self.reindex();
    }

    /// Drop every keyword attached to a tag that no longer exists, so a deleted
    /// tag stops appearing in keyword browsing and its rows leave the sidecar.
    pub(crate) fn forget_tag(&mut self, tag_key: &str) {
        self.forget_tags([tag_key]);
    }

    /// [`Self::forget_tag`] for many tags: one pass over the sidecar to find
    /// their spellings, and one reindex.
    pub(crate) fn forget_tags<'a>(&mut self, tag_keys: impl IntoIterator<Item = &'a str>) {
        let index = self.spellings_index();
        let mut removed = false;
        for tag_key in tag_keys {
            for key in index.get(&key_identity(tag_key)).into_iter().flatten() {
                if Arc::make_mut(&mut self.by_tag).remove(key).is_some() {
                    self.touched.insert(key.clone());
                    removed = true;
                }
            }
        }
        if removed {
            self.reindex();
        }
    }

    /// Carry a tag's keywords to its new key after a rename.
    ///
    /// The sidecar outlives the session, so a rename that skipped this would
    /// leave the keywords filed under a key nothing resolves any more — the tag
    /// would silently lose them, and keyword browsing would list a path that no
    /// longer exists. Any keywords already at `new_key` are merged rather than
    /// replaced, because the destination may be a path that was in use before.
    pub(crate) fn rekey_tag(&mut self, old_key: &str, new_key: &str) {
        self.rekey_tags([(old_key, new_key)]);
    }

    /// [`Self::rekey_tag`] for many renames, in order: one pass over the
    /// sidecar to find their spellings, and one reindex. A folder move
    /// renames every tag in it, and doing each alone scanned the whole
    /// sidecar and rebuilt its index once per tag.
    pub(crate) fn rekey_tags<'a>(&mut self, moves: impl IntoIterator<Item = (&'a str, &'a str)>) {
        let mut index = self.spellings_index();
        let mut changed = false;
        for (old_key, new_key) in moves {
            if old_key == new_key {
                continue;
            }
            // Every spelling of the old key, but not the new key itself when
            // only its letter case or separators change.
            let old_identity = key_identity(old_key);
            let from: Vec<String> = index
                .get(&old_identity)
                .into_iter()
                .flatten()
                .filter(|key| *key != new_key)
                .cloned()
                .collect();
            if from.is_empty() {
                continue;
            }
            let by_tag = Arc::make_mut(&mut self.by_tag);
            for key in &from {
                let Some(moved) = by_tag.remove(key) else {
                    continue;
                };
                let list = by_tag.entry(new_key.to_owned()).or_default();
                for keyword in moved {
                    if !list.iter().any(|existing| existing == &keyword) {
                        list.push(keyword);
                    }
                }
                list.sort();
                self.touched.insert(key.clone());
            }
            // Kept in step, so a later rename in the batch finds the tag
            // where this one put it.
            if let Some(keys) = index.get_mut(&old_identity) {
                keys.retain(|key| !from.contains(key));
            }
            let spellings = index.entry(key_identity(new_key)).or_default();
            if !spellings.iter().any(|key| key == new_key) {
                spellings.push(new_key.to_owned());
            }
            self.touched.insert(new_key.to_owned());
            changed = true;
        }
        if changed {
            self.reindex();
        }
    }

    /// Carry a folder's keywords, and those of every folder inside it, to its
    /// new key after a rename or move. Keys compare as paths do: letter case
    /// and separators aside.
    pub(crate) fn rekey_folder(&mut self, old_key: &str, new_key: &str) {
        let old = key_identity(old_key);
        if old == key_identity(new_key) {
            return;
        }
        let moving: Vec<(String, String)> = self
            .by_tag
            .keys()
            .filter_map(|key| {
                let identity = key_identity(key);
                let rest = if identity == old {
                    ""
                } else if crate::core::tag_path::is_within(&identity, &old) {
                    &key[old.len()..]
                } else {
                    return None;
                };
                Some((key.clone(), format!("{new_key}{rest}")))
            })
            .collect();
        self.rekey_tags(moving.iter().map(|(from, to)| (from.as_str(), to.as_str())));
    }

    /// Drop the keywords of a deleted folder and every folder inside it.
    pub(crate) fn forget_folder(&mut self, folder_key: &str) {
        let old = key_identity(folder_key);
        let gone: Vec<String> = self
            .by_tag
            .keys()
            .filter(|key| {
                let identity = key_identity(key);
                crate::core::tag_path::is_within(&identity, &old)
            })
            .cloned()
            .collect();
        self.forget_tags(gone.iter().map(String::as_str));
    }

    /// Folder keys carrying `keyword`.
    #[cfg(test)]
    pub(crate) fn folders_with(&self, keyword: &str) -> Vec<String> {
        self.by_tag
            .iter()
            .filter(|(key, keywords)| {
                key.starts_with(crate::core::tag_key::FOLDER_KEY_PREFIX)
                    && keywords.iter().any(|existing| existing == keyword)
            })
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Keywords already in use that match what is being typed, for picking
    /// one rather than spelling it slightly differently: those starting with
    /// `typed` first, then those containing it, the most used first within
    /// each, leaving out `except` (those the tag already has). Empty `typed`
    /// lists the most used.
    #[cfg(test)]
    pub(crate) fn suggestions(
        &self,
        typed: &str,
        except: &[String],
        limit: usize,
    ) -> Vec<(String, usize)> {
        self.suggestions_with(typed, except, limit, std::iter::empty::<&str>())
    }

    /// Whether `typed` names some keyword -- one of this store's, or one of `elsewhere`,
    /// spelled as the shared list has it -- that `except` does not already hold. The same
    /// test [`Self::suggestions`] applies, without counting, cloning, merging or sorting
    /// anything, because a search box only asks whether the word being typed could become
    /// a pill. Asking `suggestions` instead walked every tagged identity, cloned every
    /// keyword into a `BTreeMap`, merged in the whole shared catalog and sorted the
    /// result, then threw it away on `is_empty`, per frame, per word boundary in the box
    /// (the audit's WP02b-02).
    pub(crate) fn any_match<'a>(
        &self,
        typed: &str,
        except: &[String],
        elsewhere: impl IntoIterator<Item = &'a str>,
    ) -> bool {
        let typed = keyword_key(typed);
        // Both halves compare exactly as `suggestions_with` does: this store's keywords are
        // stored lowercase, so an exact comparison against the pill list is what the list
        // does; the shared catalog keeps the user's spelling, so there the same test is the
        // case-insensitive one.
        if self.by_identity.values().flatten().any(|keyword| {
            keyword.contains(&typed) && !except.iter().any(|pill| pill == keyword)
        }) {
            return true;
        }
        elsewhere.into_iter().any(|keyword| {
            folded_contains(keyword, &typed)
                && !except.iter().any(|pill| keywords_match(pill, keyword))
        })
    }

    /// [`Self::suggestions`], also offering `elsewhere`: keywords used in other
    /// games, spelled as the shared list has them, at a count of 0 when this kit
    /// has none. Borrowed, and converted to the sidecars' lowercase only for the ones
    /// that match, since the caller hands over the whole catalog per frame.
    pub(crate) fn suggestions_with<'a>(
        &self,
        typed: &str,
        except: &[String],
        limit: usize,
        elsewhere: impl IntoIterator<Item = &'a str>,
    ) -> Vec<(String, usize)> {
        let typed = keyword_key(typed);
        let mut all = self.all_keywords();
        for keyword in elsewhere {
            if !folded_contains(keyword, &typed) {
                continue;
            }
            let key = keyword_key(keyword);
            if !all.iter().any(|(existing, _)| *existing == key) {
                all.push((key, 0));
            }
        }
        let mut matches: Vec<(bool, String, usize)> = all
            .into_iter()
            .filter(|(keyword, _)| !except.contains(keyword))
            .filter_map(|(keyword, count)| {
                let starts = keyword.starts_with(&typed);
                (starts || keyword.contains(&typed)).then_some((!starts, keyword, count))
            })
            .collect();
        matches.sort_by(|a, b| a.0.cmp(&b.0).then(b.2.cmp(&a.2)).then(a.1.cmp(&b.1)));
        matches
            .into_iter()
            .take(limit)
            .map(|(_, keyword, count)| (keyword, count))
            .collect()
    }

    /// All keywords with how many tags (and folders) carry each, sorted by name.
    pub(crate) fn all_keywords(&self) -> Vec<(String, usize)> {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for keywords in self.by_identity.values() {
            for keyword in keywords {
                *counts.entry(keyword.clone()).or_default() += 1;
            }
        }
        counts.into_iter().collect()
    }

    /// The sidecar this store reads and writes.
    pub(crate) fn path(&self) -> Option<&std::path::Path> {
        self.path.as_deref()
    }

    /// How many tags and folders carry `keyword`, in every kit of the game.
    pub(crate) fn count_of(&self, keyword: &str) -> usize {
        count_in(&self.by_identity, keyword)
    }

    /// How many of one kit's tags and folders carry `keyword`: those under
    /// its loose `root`, or with no root (a cache or containers), those that
    /// aren't loose files. Kits of a game share one sidecar, so the game's
    /// count would include other kits' tags, which this kit's search never
    /// finds.
    pub(crate) fn count_in_kit(&self, keyword: &str, root: Option<&std::path::Path>) -> usize {
        let keyword = keyword.trim().to_ascii_lowercase();
        let root = root.map(crate::core::tag_key::path_identity);
        let root = root.as_deref().map(|root| root.trim_end_matches('\\'));
        self.by_identity
            .iter()
            .filter(|(key, keywords)| keywords.contains(&keyword) && key_is_in_kit(key, root))
            .count()
    }

    /// [`Self::count_in_kit`] for every keyword at once, in one pass over the
    /// sidecar, keyed by the stored (lowercase) keyword. For a list of every
    /// keyword: asking each one in turn walked the whole sidecar per row.
    pub(crate) fn counts_in_kit(&self, root: Option<&std::path::Path>) -> std::collections::HashMap<String, usize> {
        let root = root.map(crate::core::tag_key::path_identity);
        let root = root.as_deref().map(|root| root.trim_end_matches('\\'));
        let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for (key, keywords) in self.by_identity.iter() {
            if !key_is_in_kit(key, root) {
                continue;
            }
            for (index, keyword) in keywords.iter().enumerate() {
                // Once per tag, as `count_in_kit` counts tags.
                if !keywords[..index].contains(keyword) {
                    *counts.entry(keyword.clone()).or_default() += 1;
                }
            }
        }
        counts
    }

    /// Rename `old` to `new` on every tag and folder carrying it (`new`
    /// `None` removes it), as Manage Keywords does across games. Returns how
    /// many changed.
    pub(crate) fn replace_keyword(&mut self, old: &str, new: Option<&str>) -> usize {
        let old = old.trim().to_ascii_lowercase();
        let keys: Vec<String> = self
            .by_tag
            .iter()
            .filter(|(_, keywords)| keywords.contains(&old))
            .map(|(key, _)| key.clone())
            .collect();
        let changed: BTreeSet<String> = keys.iter().map(|key| key_identity(key)).collect();
        let new = new.map(|new| new.trim().to_ascii_lowercase()).filter(|new| !new.is_empty());
        // Edited in place and indexed once: one rebuild per tag made a
        // keyword on thousands of tags slow to change.
        let by_tag = Arc::make_mut(&mut self.by_tag);
        for key in keys {
            let Some(list) = by_tag.get_mut(&key) else {
                continue;
            };
            list.retain(|existing| *existing != old);
            if let Some(new) = &new
                && !list.contains(new)
            {
                list.push(new.clone());
                list.sort();
            }
            if list.is_empty() {
                by_tag.remove(&key);
            }
            self.touched.insert(key);
        }
        self.reindex();
        changed.len()
    }

    /// Tag keys carrying `keyword`.
    #[cfg(test)]
    pub(crate) fn tags_with(&self, keyword: &str) -> Vec<String> {
        self.by_tag
            .iter()
            .filter(|(_, kws)| kws.iter().any(|k| k == keyword))
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Lay this kit's changes over the sidecar as it is on disk now and write
    /// it back.
    ///
    /// The merge base must be what is really on disk. An unreadable or
    /// unparseable sidecar used to read as empty, so the save that followed
    /// wrote back only this kit's few changes and erased every other keyword
    /// for the game. Now a sidecar that cannot be read leaves the changes
    /// pending, and one that cannot be parsed is moved aside, kept, before a
    /// fresh one is written.
    pub(crate) fn save_if_dirty(&mut self) {
        if self.touched.is_empty() {
            return;
        }
        if self.retry_at.is_some_and(|at| std::time::Instant::now() < at) {
            return;
        }
        let Some(path) = self.path.clone() else {
            self.touched.clear();
            return;
        };
        // What another kit of this game saved since this one loaded, with
        // this kit's changes laid over it; this kit then sees theirs too.
        let mut merged = match read_sidecar(&path) {
            Ok(merged) => merged,
            Err(SidecarError::Unreadable(error)) => {
                // Possibly transient (a sharing violation, a permission
                // change): keep the changes and try again on a later frame,
                // telling the user once.
                self.note_save_failure(format!(
                    "Keywords not saved: could not read {}: {error}",
                    path.display()
                ));
                return;
            }
            Err(SidecarError::Unparseable(error)) => match set_aside(&path) {
                Ok(kept) => {
                    self.notice = Some(format!(
                        "The keyword file {} could not be parsed ({error}); it was kept as {} and a new one started.",
                        path.display(),
                        kept.display()
                    ));
                    // The new file starts from what this kit holds, so the
                    // tags it didn't change this time aren't dropped from it.
                    (*self.by_tag).clone()
                }
                Err(move_error) => {
                    self.note_save_failure(format!(
                        "Keywords not saved: {} could not be parsed ({error}) or moved aside ({move_error}).",
                        path.display()
                    ));
                    return;
                }
            },
        };
        // The changes stay pending until the write succeeds: a failed write
        // (a sharing violation, a full disk) is retried on a later frame
        // rather than dropping them for good.
        for key in &self.touched {
            match self.by_tag.get(key) {
                Some(keywords) => {
                    merged.insert(key.clone(), keywords.clone());
                }
                None => {
                    merged.remove(key);
                }
            }
        }
        self.by_tag = Arc::new(merged);
        self.reindex();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let result = serde_json::to_string_pretty(&self.by_tag)
            .map_err(|error| error.to_string())
            .and_then(|text| write_atomic(&path, &text));
        match result {
            Ok(()) => {
                self.touched.clear();
                self.last_failure = None;
                self.retry_at = None;
            }
            Err(error) => {
                self.note_save_failure(format!("Keywords not saved to {}: {error}", path.display()));
            }
        }
    }

    /// Hold the next save off a while, and tell the user about `message`
    /// unless it's the failure they were last told about.
    fn note_save_failure(&mut self, message: String) {
        self.retry_at = Some(std::time::Instant::now() + SAVE_RETRY);
        if self.last_failure.as_deref() != Some(message.as_str()) {
            self.notice = Some(message.clone());
            self.last_failure = Some(message);
        }
    }
}

fn count_in(by_tag: &BTreeMap<String, Vec<String>>, keyword: &str) -> usize {
    let keyword = keyword.trim().to_ascii_lowercase();
    by_tag.values().filter(|keywords| keywords.contains(&keyword)).count()
}

/// How many tags and folders carry `keyword` in the sidecar at `path`, for a
/// game with no kit open; 0 when it can't be read.
pub(crate) fn count_in_sidecar(path: &std::path::Path, keyword: &str) -> usize {
    read_sidecar(path).map_or(0, |by_tag| count_in(&by_identity(&by_tag), keyword))
}

/// Whether the sidecar at `path` can be read, so a change across games can
/// stop before touching any of them. A missing file reads as empty.
pub(crate) fn check_sidecar(path: &std::path::Path) -> Result<(), String> {
    read_sidecar(path).map(|_| ()).map_err(|error| error.message())
}

/// [`KeywordStore::replace_keyword`] on the sidecar at `path`, for a game
/// with no kit open: read, change and written back at once. A missing file
/// is left missing.
pub(crate) fn replace_in_sidecar(
    path: &std::path::Path,
    old: &str,
    new: Option<&str>,
) -> Result<usize, String> {
    if !path.exists() {
        return Ok(0);
    }
    let mut store = KeywordStore {
        by_tag: Arc::new(read_sidecar(path).map_err(|error| error.message())?),
        path: Some(path.to_owned()),
        ..KeywordStore::default()
    };
    store.reindex();
    let changed = store.replace_keyword(old, new);
    store.save_if_dirty();
    match store.take_notice() {
        Some(notice) => Err(notice),
        None => Ok(changed),
    }
}

/// Why a sidecar on disk could not be used as a merge base.
#[derive(Debug)]
enum SidecarError {
    /// The file exists but could not be read.
    Unreadable(String),
    /// The file was read but is not a keyword map.
    Unparseable(String),
}

impl SidecarError {
    fn message(&self) -> String {
        match self {
            SidecarError::Unreadable(error) => format!("Could not read the keyword file: {error}"),
            SidecarError::Unparseable(error) => {
                format!("Could not parse the keyword file: {error}")
            }
        }
    }
}

/// The sidecar at `path`; a missing file is an empty map, not an error.
fn read_sidecar(path: &std::path::Path) -> Result<BTreeMap<String, Vec<String>>, SidecarError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(SidecarError::Unreadable(error.to_string())),
    };
    serde_json::from_str(&text).map_err(|error| SidecarError::Unparseable(error.to_string()))
}

/// Rename an unparseable sidecar to a free `.unreadable` name beside it.
pub(crate) fn set_aside(path: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    for attempt in 0u32.. {
        let suffix = if attempt == 0 {
            ".unreadable".to_owned()
        } else {
            format!(".unreadable.{attempt}")
        };
        let kept = path.with_file_name(format!("{file_name}{suffix}"));
        if kept.exists() {
            continue;
        }
        std::fs::rename(path, &kept)?;
        return Ok(kept);
    }
    unreachable!("an unbounded range always yields")
}

/// Replace `path` with `text` so a crash leaves either the old file or the
/// new one, never a truncated one.
pub(crate) fn write_atomic(path: &std::path::Path, text: &str) -> Result<(), String> {
    write_bytes_atomic(path, text.as_bytes()).map_err(|error| error.to_string())
}

/// Replace `path` with `bytes` so a crash or a failed write leaves either the
/// old file or the new one, never a truncated one.
pub(crate) fn write_bytes_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut file = atomic_write_file::AtomicWriteFile::open(path)?;
    file.write_all(bytes)?;
    file.commit()
}

#[cfg(test)]
mod tests {
    //! Unit tests for keyword-store normalization and lookup.

    use super::*;
    use serde_json::{Value, json};
    use crate::core::test_kits::{compat_json, compat_samples, unique_temp_dir};

    #[test]
    fn an_unreadable_sidecar_is_reported_once_and_not_reread_every_frame() {
        let dir = unique_temp_dir("keywords-unreadable");
        // A folder where the file should be reads as an error, not as empty.
        let path = dir.join("keywords.json");
        std::fs::create_dir_all(&path).unwrap();
        let mut store = KeywordStore::default();
        store.load_at(Some(path));
        let _ = store.take_notice();
        store.add("file:a", "rock");
        store.save_if_dirty();
        assert!(store.take_notice().is_some());
        assert!(store.retry_at.is_some(), "a failure holds the next attempt off");
        store.retry_at = None;
        store.save_if_dirty();
        assert_eq!(store.take_notice(), None, "the same failure is told once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_sidecar_set_aside_keeps_the_tags_this_kit_did_not_change() {
        let dir = unique_temp_dir("keywords-set-aside");
        let path = dir.join("keywords.json");
        std::fs::write(&path, r#"{"file:a": ["rock"]}"#).unwrap();
        let mut store = KeywordStore::default();
        store.load_at(Some(path.clone()));
        std::fs::write(&path, "not json").unwrap();
        store.add("file:b", "tree");
        store.save_if_dirty();
        assert_eq!(store.keywords("file:a"), ["rock"]);
        let saved: BTreeMap<String, Vec<String>> =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.get("file:a").map(Vec::as_slice), Some(&["rock".to_owned()][..]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn removing_a_keyword_matches_it_as_adding_spelled_it() {
        let mut store = KeywordStore::default();
        store.add("file:a", "Rock");
        store.remove("file:a", "  ROCK ");
        assert!(store.keywords("file:a").is_empty());
    }

    /// A folder move renames many tags at once; done as one batch, every
    /// tag's keywords land where renaming each in turn would put them,
    /// including a tag renamed twice in the batch and spellings that differ
    /// only in case.
    #[test]
    fn renaming_many_tags_at_once_moves_each_tags_keywords() {
        let mut store = KeywordStore::default();
        store.add("file:a", "rock");
        store.add("FILE:A", "big");
        store.add("file:b", "tree");
        store.add("file:keep", "keep");
        store.rekey_tags([("file:a", "file:x"), ("file:b", "file:y"), ("file:x", "file:z")]);
        assert!(store.keywords("file:a").is_empty());
        assert!(store.keywords("file:x").is_empty(), "moved on again in the same batch");
        assert_eq!(store.keywords("file:z"), ["big", "rock"]);
        assert_eq!(store.keywords("file:y"), ["tree"]);
        assert_eq!(store.keywords("file:keep"), ["keep"]);

        store.forget_tags(["file:z", "FILE:Y"]);
        assert!(store.keywords("file:z").is_empty());
        assert!(store.keywords("file:y").is_empty());
        assert_eq!(store.keywords("file:keep"), ["keep"]);
    }

    /// A search reads a snapshot: the same one until the store changes, and a
    /// change leaves a snapshot already taken as it was.
    /// The search box asks whether a word *could* be a keyword before it paints a
    /// suggestion list, and used to ask by building the whole list -- every tagged
    /// identity, every keyword cloned into a `BTreeMap`, the shared catalog merged in, all
    /// of it sorted -- then throwing the answer away (the audit's WP02b-02). `any_match` is
    /// the cheap question; this says the two agree, including over spellings the cheap one
    /// has to compare without converting: mixed case, non-ASCII, a needle that lines up
    /// only inside a multi-byte character, and keywords the tag already has.
    #[test]
    fn the_cheap_probe_answers_what_the_suggestion_list_would() {
        let mut store = KeywordStore::default();
        for (key, keyword) in [
            ("file:a", "brute"),
            ("file:b", "brute"),
            ("file:c", "brutes"),
            ("file:a", "big brute"),
            ("file:d", "wip"),
        ] {
            store.add(key, keyword);
        }
        let pills: Vec<String> = vec!["brutes".to_owned()];
        // Spelled as the shared list keeps them: as the user typed them, not as the
        // sidecars store them.
        let elsewhere = [
            "Brute AI",
            "Mk Ready",
            "Élite Engineer",
            "ünïcode",
            "  spaced  ",
            "UNRELATED",
        ];
        for typed in [
            "", "b", "bru", "BRU", " brute ", "te a", "ai", "e e", "spac", "ed", "unrel",
            "élite", "Élite", "UNRELATED", "ünï", "ün", "zzz", "wip", "ig br",
        ] {
            for except in [&[][..], &pills[..]] {
                let listed = !store
                    .suggestions_with(typed, except, usize::MAX, elsewhere)
                    .is_empty();
                assert_eq!(
                    store.any_match(typed, except, elsewhere),
                    listed,
                    "`any_match({typed:?}, {except:?})` disagrees with the list it replaced"
                );
            }
        }
        // The list itself is unchanged by borrowing its input: a keyword from the shared
        // catalog joins in the sidecars' lowercase, only once, ranked where it always was.
        let names: Vec<String> = store
            .suggestions_with("bru", &[], usize::MAX, elsewhere)
            .into_iter()
            .map(|(name, count)| format!("{name}:{count}"))
            .collect();
        assert_eq!(
            names,
            ["brute:2", "brutes:1", "brute ai:0", "big brute:1"],
            "prefix matches first, then by use and name, with `brute ai` from the shared \
             list at a count of 0"
        );
        assert!(
            store.suggestions_with("bru", &pills, usize::MAX, ["Brute AI", "brutes"])
                .iter()
                .any(|(name, _)| name == "brute ai"),
            "a shared keyword is still offered when this kit's own are all pills"
        );
        // And `folded_contains` is `keyword_key(..).contains(..)`, byte for byte.
        for hay in ["Brute AI", "Élite Engineer", "ünïcode", "  spaced  ", "aa", "a", ""] {
            for needle in ["", "b", "br", "AI", "ai", "te e", "ün", "Ï", "é", "elite", "ced"] {
                let typed = keyword_key(needle);
                assert_eq!(
                    folded_contains(hay, &typed),
                    keyword_key(hay).contains(&typed),
                    "folding {hay:?} against {needle:?}"
                );
            }
        }
    }

    #[test]
    fn snapshots_are_shared_and_edits_do_not_change_an_in_flight_search() {
        let mut store = KeywordStore::default();
        store.add("file:a", "hero");
        let before = store.snapshot();
        assert!(Arc::ptr_eq(&before, &store.snapshot()));
        store.add("file:a", "hero");
        assert!(
            Arc::ptr_eq(&before, &store.snapshot()),
            "a no-op edit must not invalidate a search"
        );
        store.add("file:a", "wip");
        assert_eq!(before.get("file:a").unwrap(), &["hero"]);
        assert_eq!(store.keywords("file:a"), &["hero", "wip"]);
        assert!(!Arc::ptr_eq(&before, &store.snapshot()));
    }

    /// A tag's key can be spelled with either separator depending on how
    /// it was reached, so a sidecar can hold one tag under two spellings, or
    /// under one its key today doesn't use. Lookups and counts treat them as
    /// the one tag, removing takes it off every spelling, and a kit counts
    /// only its own tags: kits of a game share the sidecar.
    #[test]
    fn keys_spelled_differently_are_one_tag_and_counts_stay_in_the_kit() {
        let mut store = KeywordStore::default();
        store.add("file:C:\\Kit\\tags\\objects/brute\\brute.model", "wip");
        store.add("file:C:\\Kit\\tags\\objects\\brute\\brute.model", "wip");
        store.add("file:C:\\Kit\\tags\\objects/brute\\brute.collision_model", "needs work");
        store.add("folder:C:\\Kit\\tags\\objects\\brute", "wip");
        store.add("file:C:\\Other\\tags\\objects\\brute\\brute.model", "wip");
        store.add("file:C:\\Kit\\tags_old\\a.model", "wip");
        let live = "file:C:\\Kit\\tags\\objects\\brute\\brute.collision_model";
        assert_eq!(store.keywords(live), ["needs work"]);
        assert_eq!(keywords_in(&store.snapshot(), live), ["needs work"]);
        assert_eq!(store.count_of("wip"), 4);
        let root = std::path::Path::new("C:\\Kit\\tags");
        assert_eq!(store.count_in_kit("wip", Some(root)), 2);
        assert_eq!(store.count_in_kit("WIP", Some(std::path::Path::new("c:/kit/tags/"))), 2);
        assert_eq!(store.count_in_kit("wip", None), 0);
        let counts = store.counts_in_kit(Some(root));
        assert_eq!(counts.get("wip"), Some(&2));
        assert_eq!(counts.get("needs work"), Some(&1));
        assert!(store.counts_in_kit(None).is_empty());
        store.remove("file:C:\\Kit\\tags\\objects\\brute\\brute.model", "wip");
        assert_eq!(store.count_in_kit("wip", Some(root)), 1);
        assert!(store.by_tag.keys().all(|key| !key.ends_with("brute.model") || key.contains("Other")));
        store.rekey_tag(live, "file:C:\\Kit\\tags\\objects\\brute\\renamed.collision_model");
        assert!(store.keywords(live).is_empty());
        assert_eq!(store.count_in_kit("needs work", Some(root)), 1);
    }

    /// Suggestions put what starts with the typed text first, then what
    /// contains it, the most used first, and leave out the tag's own.
    #[test]
    fn suggestions_rank_prefixes_then_use_and_skip_the_tags_own() {
        let mut store = KeywordStore::default();
        for (key, keyword) in [
            ("file:a", "brute"),
            ("file:b", "brute"),
            ("file:c", "brutes"),
            ("file:a", "big brute"),
            ("file:d", "wip"),
        ] {
            store.add(key, keyword);
        }
        let names = |list: Vec<(String, usize)>| list.into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        assert_eq!(names(store.suggestions("Bru", &[], 8)), ["brute", "brutes", "big brute"]);
        assert_eq!(store.suggestions("bru", &[], 8)[0], ("brute".to_owned(), 2));
        assert_eq!(names(store.suggestions("bru", &["brute".to_owned()], 8)), ["brutes", "big brute"]);
        assert_eq!(names(store.suggestions("", &[], 2)), ["brute", "big brute"]);
        assert!(store.suggestions("zzz", &[], 8).is_empty());
    }

    /// A folder's keywords follow it, and the folders inside it, through a
    /// rename, whatever the letter case; a folder whose name only starts the
    /// same stays put. Deleting the folder drops them all.
    #[test]
    fn folder_keywords_follow_renames_and_go_with_deletes() {
        let mut store = KeywordStore::default();
        store.add(r"folder:C:\tags\objects\brute", "covenant");
        store.add(r"folder:C:\tags\objects\brute\fx", "effects");
        store.add(r"folder:C:\tags\objects\brutes", "other");
        store.rekey_folder(r"folder:c:\TAGS\objects\brute", r"folder:C:\tags\objects\jiralhanae");
        assert_eq!(store.keywords(r"folder:C:\tags\objects\jiralhanae"), ["covenant"]);
        assert_eq!(store.keywords(r"folder:C:\tags\objects\jiralhanae\fx"), ["effects"]);
        assert_eq!(store.keywords(r"folder:C:\tags\objects\brutes"), ["other"]);
        assert!(store.keywords(r"folder:C:\tags\objects\brute").is_empty());
        assert_eq!(store.folders_with("covenant"), [r"folder:C:\tags\objects\jiralhanae"]);
        store.forget_folder(r"folder:C:\tags\objects\jiralhanae");
        assert!(store.folders_with("covenant").is_empty());
        assert!(store.folders_with("effects").is_empty());
        assert_eq!(store.folders_with("other").len(), 1);
    }

    #[test]
    fn add_dedupes_and_remove_clears() {
        let mut store = KeywordStore::default();
        store.add("file:a", "Hero");
        store.add("file:a", "hero"); // case-insensitive dedupe
        store.add("file:a", "wip");
        assert_eq!(store.keywords("file:a"), &["hero", "wip"]);
        assert_eq!(
            store.all_keywords(),
            vec![("hero".to_owned(), 1), ("wip".to_owned(), 1)]
        );
        assert_eq!(store.tags_with("wip"), vec!["file:a".to_owned()]);
        store.remove("file:a", "hero");
        assert_eq!(store.keywords("file:a"), &["wip"]);
        store.remove("file:a", "wip");
        assert!(store.keywords("file:a").is_empty());
    }

    /// Two kits of one game share its sidecar. Each used to write back the whole
    /// map it loaded, so whichever saved second erased the first one's keywords.
    #[test]
    fn two_kits_of_one_game_keep_each_others_keywords() {
        let dir = std::env::temp_dir().join(format!("baboon-keywords-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("halo2_mcc_keywords.json");
        let mut first = KeywordStore::default();
        let mut second = KeywordStore::default();
        first.load_at(Some(path.clone()));
        second.load_at(Some(path.clone()));

        first.add("file:a", "hero");
        first.save_if_dirty();
        second.add("file:b", "wip");
        second.save_if_dirty();
        // A removal is a change too, and must not bring back what was removed.
        first.remove("file:a", "hero");
        first.save_if_dirty();

        let mut reloaded = KeywordStore::default();
        reloaded.load_at(Some(path));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(reloaded.keywords("file:a").is_empty());
        assert_eq!(reloaded.keywords("file:b"), &["wip"]);
        assert_eq!(second.keywords("file:b"), &["wip"]);
        assert_eq!(
            first.keywords("file:b"),
            &["wip"],
            "the first kit sees the second's on its next save"
        );
    }

    /// A sidecar that cannot be parsed used to read as an empty map; the next save
    /// then laid this kit's one change over that and wrote it back, erasing every
    /// other keyword for the game.
    #[test]
    fn an_unparseable_sidecar_is_kept_not_overwritten() {
        let dir = std::env::temp_dir().join(format!("baboon-keywords-corrupt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("halo3_mcc_keywords.json");
        // A sidecar from a crash mid-write: valid keywords, cut short.
        let original = "{\n  \"file:a\": [\n    \"hero\"\n  ],\n  \"file:b\": [\n    \"wi";
        std::fs::write(&path, original).unwrap();

        let mut store = KeywordStore::default();
        store.load_at(Some(path.clone()));
        assert!(store.take_notice().is_some(), "the user is told the file was unreadable");
        store.add("file:c", "new");
        store.save_if_dirty();
        let notice = store.take_notice();

        let kept = dir.join("halo3_mcc_keywords.json.unreadable");
        let kept_text = std::fs::read_to_string(&kept).ok();
        let mut reloaded = KeywordStore::default();
        reloaded.load_at(Some(path));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            kept_text.as_deref(),
            Some(original),
            "the unparseable sidecar survives, byte for byte"
        );
        assert!(notice.is_some_and(|notice| notice.contains("unreadable")));
        assert_eq!(reloaded.keywords("file:c"), &["new"]);
    }

    /// A sidecar that exists but cannot be read is never written over: the
    /// change stays pending until the file can be read again.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_sidecar_keeps_the_change_pending() {
        let dir = std::env::temp_dir().join(format!("baboon-keywords-unreadable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A directory where the file should be reads as an error other than
        // "not found" on every platform user, root included.
        let path = dir.join("halo3_mcc_keywords.json");
        std::fs::create_dir_all(&path).unwrap();

        let mut store = KeywordStore { path: Some(path.clone()), ..Default::default() };
        store.add("file:c", "new");
        store.save_if_dirty();
        assert!(store.take_notice().is_some_and(|notice| notice.contains("could not read")));
        assert!(path.is_dir(), "nothing replaced what is at the sidecar path");

        std::fs::remove_dir_all(&path).unwrap();
        std::fs::write(&path, "{\"file:a\": [\"hero\"]}").unwrap();
        // A failed save holds the next attempt off a while; skip the wait.
        store.retry_at = None;
        store.save_if_dirty();
        let mut reloaded = KeywordStore::default();
        reloaded.load_at(Some(path));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(reloaded.keywords("file:a"), &["hero"]);
        assert_eq!(reloaded.keywords("file:c"), &["new"], "the pending change lands once readable");
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_sidecar_write_keeps_the_change_pending_until_it_lands() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = unique_temp_dir("baboon-keywords-unwritable");
        let path = dir.join("halo3_mcc_keywords.json");
        std::fs::write(&path, "{\"file:a\": [\"hero\"]}").unwrap();
        // A read-only folder still lets the sidecar be read, but the atomic
        // write cannot create its temporary file beside it.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();

        let mut store = KeywordStore { path: Some(path.clone()), ..Default::default() };
        store.add("file:c", "new");
        store.save_if_dirty();
        let failed = store.take_notice().is_some_and(|notice| notice.contains("not saved"));

        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        if !failed {
            // Running as root ignores the folder's permissions.
            let _ = std::fs::remove_dir_all(&dir);
            eprintln!("skipping: the read-only folder was still writable");
            return;
        }
        // A failed save holds the next attempt off a while; skip the wait.
        store.retry_at = None;
        store.save_if_dirty();
        let mut reloaded = KeywordStore::default();
        reloaded.load_at(Some(path));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(reloaded.keywords("file:a"), &["hero"]);
        assert_eq!(reloaded.keywords("file:c"), &["new"], "the pending change lands once writable");
    }

    // Every saved format Baboon reads, fed through the real readers from the
    // synthetic samples in `testdata/compat` (see its README; regenerate with
    // `gen_samples.py`). Old files must keep loading, files a newer build wrote
    // must not be destroyed by this one, and the cases a reader refuses are
    // pinned beside the ones it accepts, so a reader that accepted everything
    // would fail here too.

    #[test]
    fn compat_keyword_sidecars() {
        let mut store = crate::core::keywords::KeywordStore::default();
        store.load_at(Some(compat_samples().join("keywords/haloce_evolved_keywords.json")));
        let keys = compat_json("tag_keys.json");
        let key = |kind: &str| keys[kind].as_str().unwrap().to_owned();
        assert_eq!(store.keywords(&key("newtag_ce")), ["cinematic"]);
        assert_eq!(store.keywords(&key("ublock_mod")), ["copy"]);
        store.load_at(Some(compat_samples().join("keywords/halo3_mcc_keywords.json")));
        assert_eq!(store.keywords(&key("legacy_bare")), ["wip"], "bare keys are read");
        assert_eq!(store.keywords(&key("file_windows")), ["favorite", "rifle"]);

        // A sidecar cut short mid-write reads as empty and says so; the next save
        // moves it aside byte for byte before starting a new one (41bd542).
        let corrupt = std::fs::read(compat_samples().join("keywords/halo4_mcc_keywords.corrupt.json")).unwrap();
        let scratch = unique_temp_dir("keywords");
        let sidecar = scratch.join("halo4_mcc_keywords.json");
        std::fs::write(&sidecar, &corrupt).unwrap();
        store.load_at(Some(sidecar.clone()));
        assert!(store.all_keywords().is_empty());
        assert!(store.take_notice().is_some());
        store.add(&key("file_posix"), "Storm");
        store.save_if_dirty();
        assert_eq!(
            std::fs::read(scratch.join("halo4_mcc_keywords.json.unreadable")).unwrap(),
            corrupt
        );
        let written: Value = serde_json::from_slice(&std::fs::read(&sidecar).unwrap()).unwrap();
        assert_eq!(written, json!({ key("file_posix"): ["storm"] }));
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// Manage Keywords' rename and delete: every tag and folder carrying the
    /// keyword changes, in an open kit's store and in a game's file alike.
    #[test]
    fn a_keyword_is_renamed_or_removed_everywhere_it_is_used() {
        let mut store = KeywordStore::default();
        store.add("a", "brutes");
        store.add("b", "brutes");
        store.add("b", "brute");
        store.add("c", "other");
        assert_eq!(store.count_of("Brutes"), 2);
        assert_eq!(store.replace_keyword("brutes", Some("Brute")), 2);
        assert_eq!(store.keywords("a"), ["brute"]);
        assert_eq!(store.keywords("b"), ["brute"]);
        assert_eq!(store.replace_keyword("other", None), 1);
        assert!(store.keywords("c").is_empty());

        let dir = unique_temp_dir("keyword_replace");
        let path = dir.join("halo2_mcc_keywords.json");
        std::fs::write(&path, r#"{"x": ["wip", "keep"], "y": ["wip"]}"#).unwrap();
        assert_eq!(count_in_sidecar(&path, "WIP"), 2);
        assert_eq!(replace_in_sidecar(&path, "wip", None), Ok(2));
        let written: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(written, json!({ "x": ["keep"] }));
        assert_eq!(replace_in_sidecar(&dir.join("missing.json"), "wip", None), Ok(0));
        assert!(!dir.join("missing.json").exists());
        // A change across games checks each file first: a missing one is
        // fine, a broken one stops it.
        assert_eq!(check_sidecar(&path), Ok(()));
        assert_eq!(check_sidecar(&dir.join("missing.json")), Ok(()));
        let broken = dir.join("halo3_mcc_keywords.json");
        std::fs::write(&broken, "not json").unwrap();
        assert!(check_sidecar(&broken).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
