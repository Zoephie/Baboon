//! What Baboon keeps of a loose kit between sessions, in one SQLite file for
//! all kits: its entries, which tag references which, and each tag's field
//! values ([`super::rows`]). Only what is dear to make and small to keep; no
//! decoded pictures or meshes, which are made again as fast as they are read.
//!
//! A tag's row in `tags` has a number, by which its links and its values are
//! filed, and the fingerprint of its file. What is known of a tag was read
//! from the file of that fingerprint: a row that takes another one loses its
//! links and values with it.

use blam_tags::tag_files::tag_files_sync::TagFileStamp;
use blam_tags::tag_files::tag_group_dependencies::TagDependencyRef;

use super::rows::{DeflatedText, KitTagRow, KnownText, SavedTextKey, TagFacts, TagValues, text_is_searched};
use super::*;

#[cfg(test)]
thread_local! {
    pub(crate) static ENTRY_INDEX_WRITES: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
    pub(crate) static ENTRY_REFRESH_FILE_CHECKS: std::cell::RefCell<Option<std::sync::Arc<AtomicUsize>>> = const { std::cell::RefCell::new(None) };
    /// How many workers the refresh splits its files across, in place of one
    /// per core: a test of the split has to choose it, as a one-core runner
    /// would otherwise only ever make one chunk.
    pub(crate) static ENTRY_REFRESH_WORKERS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Returns the legacy per-game JSON entry-index path used for migration.
pub fn index_path(game: &str) -> PathBuf {
    baboon_cache_path(&format!("{game}_index.json"))
}

/// Legacy JSON reverse-dependency path. New saves use [`index_db_path`].
pub fn reverse_dependency_index_path(game: &str) -> PathBuf {
    baboon_cache_path(&format!("{game}_reverse_dependencies.json"))
}

/// Returns the shared SQLite index path used by current entry/dependency caches.
pub fn index_db_path() -> PathBuf {
    // Tests write and delete index rows for their temporary kits. Pointed at
    // the developer's real cache, a test that panicked before cleaning up left
    // its rows there; a database of their own in the temp folder keeps the
    // real one untouched.
    #[cfg(test)]
    {
        std::env::temp_dir().join("baboon-tests").join("indexes.sqlite3")
    }
    #[cfg(not(test))]
    {
        baboon_cache_path("indexes.sqlite3")
    }
}

/// Sidecar file storing user keywords for a game's tags (kept outside the tag
/// binaries). Keyed by tag entry key → sorted unique keyword list.
pub fn keywords_path(game: &str) -> PathBuf {
    baboon_cache_path(&format!("{game}_keywords.json"))
}

fn legacy_index_path(game: &str) -> PathBuf {
    legacy_genesis_path(&format!("{game}_index.json"))
}

fn cache_root_key(root: &Path) -> String {
    let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let key = canonical.display().to_string();
    #[cfg(windows)]
    {
        key.replace('/', "\\").to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        key
    }
}

fn cache_root_str_key(root: &str) -> String {
    cache_root_key(Path::new(root))
}

/// `filename` in Baboon's own data folder.
fn baboon_cache_path(filename: &str) -> PathBuf {
    crate::core::storage::data_path(filename)
}

/// `filename` in Genesis's data folder: the same root as installed-mode
/// state (see `user_data_root`), for the legacy Genesis files, which are
/// read, not written.
fn legacy_genesis_path(filename: &str) -> PathBuf {
    crate::core::storage::user_data_root("Genesis", "genesis").join(filename)
}

/// Persist `entries` to the shared SQLite index DB. Called from the background
/// worker after a full scan completes so it never blocks the UI thread.
/// `root` is recorded so a stale index from a different folder for the same
/// game is rejected on load.
pub fn save_entry_index(game: &str, root: &Path, entries: &[TagEntry]) -> Result<()> {
    flush_index_row_writes();
    save_entry_index_to_db(game, root, entries, |_| RowFingerprint::Current)
}

/// Write a legacy JSON index into the database with the fingerprints it was
/// saved with, never the files' current ones: a current one would tell the
/// next refresh that a file changed since the JSON was written is up to
/// date, and its stale group, path and references would stay for good. An
/// entry the JSON held no fingerprint for is written without one, so the
/// refresh reads it.
fn migrate_legacy_entry_index(
    game: &str,
    root: &Path,
    entries: &[TagEntry],
    fingerprints: &HashMap<String, EntryFingerprint>,
) -> Result<()> {
    save_entry_index_to_db(game, root, entries, |entry| {
        let saved = entry_relative_path(root, entry).and_then(|rel| fingerprints.get(&normalize_rel_path(&rel)).copied());
        match saved {
            Some(fingerprint) => RowFingerprint::Stamped(ReadStamp(Some(fingerprint))),
            None => RowFingerprint::Unknown,
        }
    })
}

/// [`upsert_entry_with_row`] of a tag nobody has read. Only tests ask for it by
/// this name: the app queues an [`IndexRowWrite`].
#[cfg(test)]
pub fn upsert_entry_index_row(game: &str, root: &Path, entry: &TagEntry) -> Result<bool> {
    upsert_entry_with_row(game, root, entry, None)
}

/// A tag file's fingerprint, taken before its contents are read.
///
/// A row's fingerprint is what tells the next refresh the tag is up to date,
/// so it must not be newer than what the row's references were read from. A
/// stat taken when the row is written is: a kit tool saving the file between
/// the read and the write leaves the new fingerprint over the old references,
/// and no refresh looks at the tag again. A stamp taken first can only be
/// older than the contents, which costs one extra read on the next refresh.
#[derive(Clone, Copy, Debug)]
pub struct ReadStamp(pub(super) Option<EntryFingerprint>);

impl ReadStamp {
    /// Stat `entry`'s file now, before reading it. A file that cannot be
    /// stat'ed stamps nothing, so its row is written without a fingerprint
    /// and the next refresh reads it again.
    pub fn take(entry: &TagEntry) -> Self {
        Self(entry_file_path(entry).and_then(|path| file_fingerprint(path).ok().flatten()))
    }

    /// No fingerprint: the row is written without one, so the next refresh
    /// treats the tag as changed and reads it again.
    pub fn unknown() -> Self {
        Self(None)
    }

    pub(crate) fn still_current(self, entry: &TagEntry) -> bool {
        self.0.is_some() && self.0 == Self::take(entry).0
    }
}

/// What a tag's row records for its file's fingerprint.
#[derive(Clone, Copy)]
enum RowFingerprint {
    /// The file as it is now: the row is written with its references, or is
    /// part of a complete index.
    Current,
    /// The file as it was when the caller started reading it.
    Stamped(ReadStamp),
    /// None, so the next refresh treats the tag as changed and reads it.
    Unknown,
}

impl RowFingerprint {
    /// The fingerprint to record for the tag file at `path`.
    fn of_file(self, path: Option<&Path>) -> Option<EntryFingerprint> {
        match self {
            RowFingerprint::Current => path.and_then(|path| file_fingerprint(path).ok().flatten()),
            RowFingerprint::Stamped(ReadStamp(fingerprint)) => fingerprint,
            RowFingerprint::Unknown => None,
        }
    }
}

/// Record one tag in an index that already exists, over any row with the same
/// key: its entry, its references and its values, in one transaction. Returns
/// `false` without writing when `root` has no index yet: a single row would
/// otherwise load back as a complete one-tag index.
///
/// This is what a single-file change calls: [`save_entry_index`] rewrites
/// every row and stats every tag file.
///
/// `row` is `None` when the tag was not read. Its entry is then recorded
/// without a fingerprint: a current one would tell the next refresh the tag is
/// up to date, so its references would never be read. Without one the refresh
/// probes the file, reads its references and records both together.
///
/// The row holds the file's fingerprint, which is what tells the next refresh
/// the tag is up to date. Written apart, a failure between the two left the
/// fingerprint current over references that were not, which no later refresh
/// would notice. Together, a failure leaves both as they were, and the next
/// refresh sees the change again.
pub fn upsert_entry_with_row(game: &str, root: &Path, entry: &TagEntry, row: Option<&KitTagRow>) -> Result<bool> {
    let Some(mut writer) = EntryIndexWriter::open(game, root)? else {
        return Ok(false);
    };
    let fingerprint = if row.is_some() { RowFingerprint::Current } else { RowFingerprint::Unknown };
    writer.write(root, entry, row, fingerprint)?;
    Ok(true)
}

/// Apply a refactor's changed entry/reference rows atomically. A missing cache
/// returns false so the worker can bootstrap a complete snapshot instead.
pub fn patch_refactor_indexes(
    game: &str,
    root: &Path,
    removed: &[String],
    changed: &[TagEntry],
    index: &TagDependencies,
) -> Result<bool> {
    let mut conn = open_index_db()?;
    let Some(source_id) = source_id(&conn, game, root)? else { return Ok(false); };
    let tx = write_transaction(&mut conn)?;
    if !has_reference_index(&tx, source_id)? { return Ok(false); }
    let saved = saved_tags(&tx, source_id)?;
    for (key, deps) in index.tags() {
        let tag_id = match saved.get(key) {
            Some(tag) if tag.links_known => continue,
            Some(tag) => tag.id,
            None => insert_unlisted_tag(&tx, source_id, key, RowFingerprint::Current)?,
        };
        replace_links(&tx, source_id, tag_id, deps)?;
    }
    for (key, tag) in &saved {
        if tag.links_known && !index.contains_tag(key) {
            forget_links(&tx, source_id, tag.id)?;
        }
    }
    for entry in changed {
        if index.contains_tag(&entry.key) {
            let tag_id = upsert_tag_row(&tx, source_id, root, entry, RowFingerprint::Current)?;
            replace_links(&tx, source_id, tag_id, index.dependencies_of(&entry.key))?;
        } else if let Some(tag) = saved.get(&entry.key) {
            // Do not advance the fingerprint of a tag whose references could
            // not be read. The next refresh must still retry it.
            forget_links(&tx, source_id, tag.id)?;
        }
    }
    for key in removed {
        delete_tag_row(&tx, source_id, key)?;
    }
    drop_leftover_rows(&tx, source_id)?;
    tx.commit().context("commit refactor index update")?;
    Ok(true)
}

/// Writes many tags' rows and references through one connection: what a
/// refresh that found many changed tags uses. Each tag still goes in its own
/// transaction, as [`upsert_entry_with_row`] does. Opening the index for every
/// tag reran its pragmas each time, half of what a refresh after a checkout
/// spent.
pub struct EntryIndexWriter {
    conn: Connection,
    source_id: i64,
    /// Whether the source has a reference index, once it was seen to have one.
    has_references: bool,
}

impl EntryIndexWriter {
    /// The writer for `root`'s index, or `None` when it has no index yet (see
    /// [`upsert_entry_with_row`]).
    pub fn open(game: &str, root: &Path) -> Result<Option<Self>> {
        let conn = open_index_db()?;
        let Some(source_id) = source_id(&conn, game, root)? else {
            return Ok(None);
        };
        let has_references = has_reference_index(&conn, source_id)?;
        Ok(Some(Self { conn, source_id, has_references }))
    }

    /// [`upsert_entry_with_row`], through this writer, recording the
    /// fingerprint `stamp` took before `row` was read.
    pub fn upsert_with_row(
        &mut self,
        root: &Path,
        entry: &TagEntry,
        row: Option<&KitTagRow>,
        stamp: ReadStamp,
    ) -> Result<()> {
        let fingerprint = if row.is_some() { RowFingerprint::Stamped(stamp) } else { RowFingerprint::Unknown };
        self.write(root, entry, row, fingerprint)
    }

    fn write(
        &mut self,
        root: &Path,
        entry: &TagEntry,
        row: Option<&KitTagRow>,
        fingerprint: RowFingerprint,
    ) -> Result<()> {
        let source_id = self.source_id;
        let tx = write_transaction(&mut self.conn)?;
        let path = entry_file_path(entry);
        let read_from = fingerprint.of_file(path);
        let saved = saved_tag(&tx, source_id, &entry.key)?;
        if row.is_some()
            && let Some(saved) = &saved
            && saved.fingerprint.is_some()
            && saved.fingerprint != read_from
            && saved.fingerprint == RowFingerprint::Current.of_file(path)
        {
            // A newer writer already indexed the actual file while this
            // worker was reading the previous one.
            return Ok(());
        }
        let fingerprint = RowFingerprint::Stamped(ReadStamp(read_from));
        let tag_id = write_tag_row(&tx, source_id, root, entry, fingerprint, saved.as_ref())?;
        if let Some(row) = row {
            // References alone, for a source that has no index of them, would
            // load back as a complete index of one tag. Saved meanwhile, an
            // index shows by its links; asked for in full once, at the open.
            self.has_references = self.has_references || has_links(&tx, source_id)?;
            if self.has_references {
                let references = row.references.iter();
                replace_links(
                    &tx,
                    source_id,
                    tag_id,
                    references.map(|dep| TagDependencyRef { group_tag: dep.group_tag, rel_path: &dep.rel_path }),
                )?;
            }
            write_values(&tx, source_id, tag_id, &row.values)?;
        }
        tx.commit().context("commit entry index row")?;
        if let Some(row) = row {
            row.values.text.now_saved_under(SavedTextKey {
                source_id, key: Arc::from(entry.key.as_str()), fingerprint: read_from,
            });
        }
        Ok(())
    }

    /// Remove one tag's index row, its references and its values.
    pub fn delete_with_dependencies(&mut self, key: &str) -> Result<()> {
        delete_tag_row(&self.conn, self.source_id, key)
    }

    /// A refresh can finish after a deleted tag was recreated and indexed.
    pub(crate) fn delete_obsolete(&mut self, key: &str) -> Result<()> {
        let tx = write_transaction(&mut self.conn)?;
        let current = RowFingerprint::Current.of_file(file_key_path(key));
        if current.is_some()
            && saved_tag(&tx, self.source_id, key)?.is_some_and(|saved| saved.fingerprint == current)
        {
            return Ok(());
        }
        delete_tag_row(&tx, self.source_id, key)?;
        tx.commit().context("commit obsolete entry removal")?;
        Ok(())
    }
}

/// Remove one tag's row from an existing index, with its references and
/// values. Like [`upsert_entry_with_row`], a folder with no index is left
/// without one.
///
/// The references go too. Left behind, the next launch loads the deleted tag
/// back as a referrer of everything it pointed at, and no refresh removes it:
/// with its entry row gone it never reaches the refresh's removed keys.
pub fn delete_entry_index_row(game: &str, root: &Path, key: &str) -> Result<bool> {
    let Some(mut writer) = EntryIndexWriter::open(game, root)? else {
        return Ok(false);
    };
    writer.delete_with_dependencies(key)?;
    Ok(true)
}

/// A single-row index write made for the UI thread, run on
/// [`IndexRowWriter`]'s thread instead: each opens the index database, which
/// is a file open and pragmas on the thread that draws.
pub(crate) enum IndexRowWrite {
    /// [`upsert_entry_with_row`].
    Upsert { game: GameId, root: PathBuf, entry: Box<TagEntry>, row: Option<KitTagRow> },
    /// [`delete_entry_index_row`].
    Delete { game: GameId, root: PathBuf, key: String },
}

impl IndexRowWrite {
    fn run(self, saved: Option<TagFileStamp>) -> Result<bool> {
        match self {
            IndexRowWrite::Upsert { game, root, entry, row } => {
                if let Some(saved) = saved {
                    let stamp = ReadStamp::take(&entry);
                    // Do not put a newer file's fingerprint on the bytes
                    // the save worker wrote. Take the fingerprint first so
                    // it cannot describe a write after this comparison.
                    let current = entry_file_path(&entry)
                        .and_then(|path| TagFileStamp::of_file(path).ok());
                    if !current.is_some_and(|current| saved.same_content(&current)) {
                        return Ok(false);
                    }
                    let Some(mut writer) = EntryIndexWriter::open(game.as_str(), &root)? else {
                        return Ok(false);
                    };
                    writer.upsert_with_row(&root, &entry, row.as_ref(), stamp)?;
                    return Ok(true);
                }
                upsert_entry_with_row(game.as_str(), &root, &entry, row.as_ref())
            }
            IndexRowWrite::Delete { game, root, key } => delete_entry_index_row(game.as_str(), &root, &key),
        }
    }

    /// Run it, and report a failure to `notices`. The row is a cache: a
    /// failed write leaves it stale until the next refresh rewrites it from
    /// the files, which is what the notice says.
    fn run_reporting(self, notices: &super::SourceNotices, saved: Option<TagFileStamp>) {
        let what = match &self {
            IndexRowWrite::Upsert { entry, .. } => entry.display_path.clone(),
            IndexRowWrite::Delete { key, .. } => key.clone(),
        };
        if let Err(error) = self.run(saved) {
            notices.push(format!(
                "Could not update the tag index for {what} ({error:#}); it catches up at the next refresh."
            ));
        }
    }
}

enum IndexRowMessage {
    /// A write, and the notices of the source it was made for.
    Write(IndexRowWrite, super::SourceNotices, Option<TagFileStamp>),
    /// Answered once every write sent before it has run.
    Flush(std::sync::mpsc::Sender<()>),
}

/// One thread that runs [`IndexRowWrite`]s in the order they were sent.
///
/// Every reader of the index that a queued write could race waits for the
/// queue first ([`flush_index_row_writes`]): a refresh, a load, a full save.
/// Without that a refresh could read the index before a delete landed and
/// write the deleted tag's row back, or a full save could be overwritten by
/// an older upsert. A refresh that started earlier still runs: what it reads
/// is the file system, and the next one sees what the queue wrote.
struct IndexRowWriter {
    sender: std::sync::Mutex<std::sync::mpsc::Sender<IndexRowMessage>>,
}

static INDEX_ROW_WRITER: std::sync::OnceLock<IndexRowWriter> = std::sync::OnceLock::new();

fn index_row_writer() -> &'static IndexRowWriter {
    INDEX_ROW_WRITER.get_or_init(|| {
        let (sender, receiver) = std::sync::mpsc::channel::<IndexRowMessage>();
        // A thread that cannot start leaves `receiver` dropped, and every
        // send fails, which `queue_index_row_write` answers by writing inline.
        let _ = std::thread::Builder::new()
            .name("index row writer".to_owned())
            .spawn(move || {
                for message in receiver {
                    match message {
                        IndexRowMessage::Write(write, notices, saved) => write.run_reporting(&notices, saved),
                        IndexRowMessage::Flush(done) => _ = done.send(()),
                    }
                }
            });
        IndexRowWriter { sender: std::sync::Mutex::new(sender) }
    })
}

/// Run `write` on the index row writer's thread, after every write queued
/// before it; a failure is reported to `notices`.
pub(crate) fn queue_index_row_write(write: IndexRowWrite, notices: &super::SourceNotices) {
    queue_index_row_write_at(write, notices, None);
}

fn queue_index_row_write_at(
    write: IndexRowWrite, notices: &super::SourceNotices, saved: Option<TagFileStamp>,
) {
    let sender = index_row_writer().sender.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Err(std::sync::mpsc::SendError(IndexRowMessage::Write(write, notices, saved))) =
        sender.send(IndexRowMessage::Write(write, notices.clone(), saved))
    {
        drop(sender);
        write.run_reporting(&notices, saved);
    }
}

/// [`queue_index_row_write`] in the app; inline under test, where a test
/// that changes a source reads its index row straight after.
/// `queued_index_row_writes_land_in_order_before_a_flush_returns` covers the
/// queue itself.
pub(crate) fn write_index_row_soon(write: IndexRowWrite, notices: &super::SourceNotices) {
    #[cfg(not(test))]
    queue_index_row_write(write, notices);
    #[cfg(test)]
    write.run_reporting(notices, None);
}

pub(crate) fn write_saved_index_row_soon(
    write: IndexRowWrite, saved: TagFileStamp, notices: &super::SourceNotices,
) {
    #[cfg(not(test))]
    queue_index_row_write_at(write, notices, Some(saved));
    #[cfg(test)]
    write.run_reporting(notices, Some(saved));
}

/// Wait until every queued [`IndexRowWrite`] has run. Cheap when nothing was
/// queued, and never started a writer thread that was not running.
pub(crate) fn flush_index_row_writes() {
    let Some(writer) = INDEX_ROW_WRITER.get() else { return };
    let (done, wait) = std::sync::mpsc::channel();
    let sent = writer.sender.lock().unwrap_or_else(std::sync::PoisonError::into_inner).send(IndexRowMessage::Flush(done));
    if sent.is_ok() {
        let _ = wait.recv();
    }
}

/// Drop every index row a test wrote under `game`.
#[cfg(test)]
pub(crate) fn remove_test_index_rows(game: &str) {
    if let Ok(conn) = open_index_db() {
        let _ = conn.execute("DELETE FROM sources WHERE game = ?1", params![game]);
    }
}

/// Drop the index rows a test wrote for one folder under a real game, leaving
/// that game's other folders (the user's own indexes among them) alone.
#[cfg(test)]
pub(crate) fn remove_test_index_source(game: &str, root: &Path) {
    if let Ok(conn) = open_index_db() {
        let _ = conn.execute(
            "DELETE FROM sources WHERE game = ?1 AND root_key = ?2",
            params![game, cache_root_key(root)],
        );
    }
}

/// Replace one tag's links in an existing reverse-dependency index, or forget
/// them (`deps: None`). Like [`upsert_entry_index_row`], it does nothing for a
/// folder with no reference index, since a partial graph would load back as a
/// complete one. Whether it wrote.
///
/// Only tests write references alone: the app writes them with the tag's row,
/// through [`upsert_entry_with_row`].
#[cfg(test)]
pub fn save_tag_dependencies(
    game: &str,
    root: &Path,
    tag_key: &str,
    deps: Option<&[TagDependency]>,
) -> Result<bool> {
    let mut conn = open_index_db()?;
    let Some(source_id) = source_id(&conn, game, root)? else {
        return Ok(false);
    };
    let tx = write_transaction(&mut conn)?;
    if !has_reference_index(&tx, source_id)? {
        return Ok(false);
    }
    let tag_id = match saved_tag(&tx, source_id, tag_key)? {
        Some(tag) => tag.id,
        None => insert_unlisted_tag(&tx, source_id, tag_key, RowFingerprint::Current)?,
    };
    match deps {
        Some(deps) => replace_links(
            &tx,
            source_id,
            tag_id,
            deps.iter().map(|dep| TagDependencyRef { group_tag: dep.group_tag, rel_path: &dep.rel_path }),
        )?,
        None => forget_links(&tx, source_id, tag_id)?,
    }
    tx.commit().context("commit tag dependencies")?;
    Ok(true)
}

/// Values of many tags at once, after a pass over the kit. A tag is passed
/// over whose row is not of the file its values were read from: it stays
/// unknown to the next session, which reads it again.
pub fn save_tag_values(game: &str, root: &Path, values: &[(String, TagValues)]) -> Result<()> {
    flush_index_row_writes();
    let mut conn = open_index_db()?;
    let Some(source_id) = source_id(&conn, game, root)? else {
        return Ok(());
    };
    let tx = write_transaction(&mut conn)?;
    let mut saved = Vec::with_capacity(values.len());
    for (key, values) in values {
        let Some(tag) = saved_tag(&tx, source_id, key)? else {
            continue;
        };
        // Values without a stamp of their own were read from the file as it is
        // now, as far as anyone can tell.
        let read_from = values
            .text
            .read_from()
            .or_else(|| RowFingerprint::Current.of_file(file_key_path(key)));
        if read_from.is_some() && read_from == tag.fingerprint {
            write_values(&tx, source_id, tag.id, values)?;
            saved.push((key, values, read_from));
        }
    }
    tx.commit().context("commit tag values")?;
    for (key, values, fingerprint) in saved {
        values.text.now_saved_under(SavedTextKey { source_id, key: Arc::from(key.as_str()), fingerprint });
    }
    Ok(())
}

/// Which tags have values, with their facts and keys to the saved text.
/// `None` for a folder with no index.
pub(crate) fn load_saved_tag_values(game: &str, root: &Path) -> Option<Vec<(Arc<str>, TagValues)>> {
    flush_index_row_writes();
    let conn = open_index_db().ok()?;
    let source_id = source_id(&conn, game, root).ok().flatten()?;
    let mut statement = conn
        .prepare(
            "SELECT t.key, t.group_tag, v.facts, v.text IS NOT NULL, t.size, t.modified_secs, t.modified_nanos
             FROM tag_values v
             JOIN tags t ON t.source_id = v.source_id AND t.tag_id = v.tag_id
             WHERE v.source_id = ?1
             ORDER BY v.tag_id",
        )
        .ok()?;
    let rows = statement
        .query_map(params![source_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Option<Vec<u8>>>(2)?,
                row.get::<_, bool>(3)?,
                row.get::<_, Option<i64>>(4)?,
                row.get::<_, Option<i64>>(5)?,
                row.get::<_, Option<i64>>(6)?,
            ))
        })
        .ok()?;
    let mut facts = Vec::new();
    for row in rows {
        // Damaged, or saved while the group's text was not searched: the tag
        // is unknown and is read again.
        let Ok((key, group_tag, blob, has_text, size, seconds, nanos)) = row else { continue };
        let Ok(group_tag) = u32::try_from(group_tag) else { continue };
        if !has_text && text_is_searched(group_tag, None) {
            continue;
        }
        if let Some(found) = facts_of_blob(blob.as_deref()) {
            let fingerprint = match (size, seconds, nanos) {
                (Some(size), Some(seconds), Some(nanos)) => Some(EntryFingerprint {
                    size: size as u64, modified_secs: seconds as u64, modified_nanos: nanos as u32,
                }),
                _ => None,
            };
            let key: Arc<str> = key.into();
            let text = if has_text {
                DeflatedText::from_saved(SavedTextKey { source_id, key: Arc::clone(&key), fingerprint })
            } else {
                DeflatedText::not_searched()
            };
            facts.push((key, TagValues { facts: found, text }));
        }
    }
    Some(facts)
}

/// The facts as `tag_values` keeps them: a JSON list, its kind first. `None`
/// for a tag that has none.
fn facts_to_blob(facts: &TagFacts) -> Option<Vec<u8>> {
    let list = match facts {
        TagFacts::None => return None,
        TagFacts::Sound { class, compression } => serde_json::json!(["sound", class, compression]),
        TagFacts::Scenario { map_id, map_name } => serde_json::json!(["scenario", map_id, map_name]),
    };
    Some(list.to_string().into_bytes())
}

/// The facts of a [`facts_to_blob`]; `None` if the bytes are not one.
fn facts_of_blob(blob: Option<&[u8]>) -> Option<TagFacts> {
    let Some(blob) = blob else {
        return Some(TagFacts::None);
    };
    let list: serde_json::Value = serde_json::from_slice(blob).ok()?;
    let text = |at: usize| list.get(at)?.as_str().map(str::to_owned);
    match list.get(0)?.as_str()? {
        "sound" => Some(TagFacts::Sound { class: text(1)?, compression: text(2)? }),
        "scenario" => Some(TagFacts::Scenario { map_id: list.get(1)?.as_i64()?, map_name: text(2)? }),
        _ => None,
    }
}

/// Reads saved text of a particular source and file version.
pub(super) struct SavedTexts {
    conn: Connection,
}

impl SavedTexts {
    pub(super) fn open() -> Result<Self> {
        Ok(Self { conn: open_index_db()? })
    }

    /// What the database has of the text of the tag `key`; `None` if it has no
    /// values of that tag, or damaged ones.
    pub(super) fn text(&self, key: &SavedTextKey) -> Option<KnownText> {
        let mut statement = self
            .conn
            .prepare_cached(
                "SELECT v.text
                 FROM tags t
                 JOIN tag_values v ON v.source_id = t.source_id AND v.tag_id = t.tag_id
                 WHERE t.source_id = ?1 AND t.key = ?2 AND t.size IS ?3
                   AND t.modified_secs IS ?4 AND t.modified_nanos IS ?5",
            )
            .ok()?;
        let blob: Option<Vec<u8>> = statement
            .query_row(params![
                key.source_id, key.key.as_ref(), key.fingerprint.map(|fp| fp.size as i64),
                key.fingerprint.map(|fp| fp.modified_secs as i64), key.fingerprint.map(|fp| i64::from(fp.modified_nanos)),
            ], |row| row.get(0))
            .ok()?;
        unpack_saved_text(blob)
    }

    /// A bounded, ordered stream of text from the index. Search supplies the
    /// ordinal because browser order need not match the database's tag IDs.
    pub(super) fn texts(&self, requested: &[(usize, SavedTextKey)]) -> Option<HashMap<usize, KnownText>> {
        if requested.is_empty() {
            return Some(HashMap::new());
        }
        let mut sql = String::from("WITH requested(ordinal, source_id, key, size, secs, nanos) AS (VALUES ");
        for offset in 0..requested.len() {
            if offset > 0 {
                sql.push(',');
            }
            sql.push_str("(?,?,?,?,?,?)");
        }
        sql.push_str(
            ") SELECT r.ordinal, v.text FROM requested r
             JOIN tags t ON t.source_id = r.source_id AND t.key = r.key
                 AND t.size IS r.size AND t.modified_secs IS r.secs AND t.modified_nanos IS r.nanos
             JOIN tag_values v ON v.source_id = t.source_id AND v.tag_id = t.tag_id
             ORDER BY r.ordinal",
        );
        use rusqlite::types::Value;
        let integer = |n: Option<i64>| n.map_or(Value::Null, Value::Integer);
        let parameters = requested.iter().flat_map(|(ordinal, read)| {
            [
                Value::Integer(*ordinal as i64), Value::Integer(read.source_id), Value::Text(read.key.to_string()),
                integer(read.fingerprint.map(|fp| fp.size as i64)),
                integer(read.fingerprint.map(|fp| fp.modified_secs as i64)),
                integer(read.fingerprint.map(|fp| i64::from(fp.modified_nanos))),
            ]
        });
        let mut statement = self.conn.prepare_cached(&sql).ok()?;
        let mut rows = statement.query(rusqlite::params_from_iter(parameters)).ok()?;
        let mut texts = HashMap::with_capacity(requested.len());
        while let Some(row) = rows.next().ok()? {
            let ordinal = usize::try_from(row.get::<_, i64>(0).ok()?).ok()?;
            if let Some(text) = unpack_saved_text(row.get(1).ok()?) {
                texts.insert(ordinal, text);
            }
        }
        Some(texts)
    }
}

fn unpack_saved_text(blob: Option<Vec<u8>>) -> Option<KnownText> {
    match blob {
        Some(blob) => DeflatedText::text_of_blob(&blob).map(KnownText::Text),
        None => Some(KnownText::NotSearched),
    }
}

/// A tag's row, as far as writing over it needs it.
struct SavedTag {
    id: i64,
    /// `None` also for a damaged one.
    fingerprint: Option<EntryFingerprint>,
    links_known: bool,
}

/// The columns [`SavedTag::of_row`] reads, ahead of any others.
const SAVED_TAG: &str = "tag_id, size, modified_secs, modified_nanos, links_known";

impl SavedTag {
    fn of_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self { id: row.get(0)?, fingerprint: fingerprint_of_row(row, 1)?, links_known: row.get(4)? })
    }
}

/// The fingerprint in the three columns from `first`. A value out of its
/// type's range is a corrupt row, never silently truncated into some other
/// value.
fn fingerprint_of_row(row: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<Option<EntryFingerprint>> {
    let size: Option<i64> = row.get(first)?;
    let modified_secs: Option<i64> = row.get(first + 1)?;
    let modified_nanos: Option<i64> = row.get(first + 2)?;
    let size = size.and_then(|size| u64::try_from(size).ok());
    let modified_secs = modified_secs.and_then(|secs| u64::try_from(secs).ok());
    let modified_nanos = modified_nanos.and_then(|nanos| u32::try_from(nanos).ok());
    Ok(size
        .zip(modified_secs)
        .zip(modified_nanos)
        .map(|((size, modified_secs), modified_nanos)| EntryFingerprint { size, modified_secs, modified_nanos }))
}

fn saved_tag(conn: &Connection, source_id: i64, key: &str) -> Result<Option<SavedTag>> {
    conn.prepare_cached(&format!("SELECT {SAVED_TAG} FROM tags WHERE source_id = ?1 AND key = ?2"))
        .context("prepare tag row query")?
        .query_row(params![source_id, key], SavedTag::of_row)
        .optional()
        .context("query tag row")
}

/// Every row of a source, by key.
fn saved_tags(conn: &Connection, source_id: i64) -> Result<BTreeMap<String, SavedTag>> {
    let mut statement = conn
        .prepare(&format!("SELECT {SAVED_TAG}, key FROM tags WHERE source_id = ?1"))
        .context("prepare tag rows query")?;
    let rows = statement
        .query_map(params![source_id], |row| Ok((row.get(5)?, SavedTag::of_row(row)?)))
        .context("query tag rows")?;
    rows.collect::<rusqlite::Result<_>>().context("read tag rows")
}

/// Begin a transaction that writes. It takes the writer's place at once: one
/// that first reads and then writes can fail to upgrade after another worker
/// commits.
fn write_transaction(conn: &mut Connection) -> Result<rusqlite::Transaction<'_>> {
    conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).context("begin index transaction")
}

/// Whether any tag of the source has links.
fn has_links(conn: &Connection, source_id: i64) -> Result<bool> {
    conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM links WHERE source_id = ?1)")
        .and_then(|mut statement| statement.query_row(params![source_id], |row| row.get(0)))
        .context("query saved links")
}

/// Whether the source has a reference index: a tag whose references are known,
/// if only that it has none. A source without one is walked through for the
/// answer, a source with one hardly ever.
fn has_reference_index(conn: &Connection, source_id: i64) -> Result<bool> {
    Ok(has_links(conn, source_id)?
        || conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM tags WHERE source_id = ?1 AND links_known = 1)",
                params![source_id],
                |row| row.get(0),
            )
            .context("query reverse dependency index")?)
}

/// Write one tag's row, a new one or over the one its key has, and give its
/// number. A row whose file is not known to be the same loses its links and
/// values.
fn upsert_tag_row(
    conn: &Connection,
    source_id: i64,
    root: &Path,
    entry: &TagEntry,
    fingerprint: RowFingerprint,
) -> Result<i64> {
    let saved = saved_tag(conn, source_id, &entry.key)?;
    write_tag_row(conn, source_id, root, entry, fingerprint, saved.as_ref())
}

/// [`upsert_tag_row`] for a caller that has looked for the row already.
fn write_tag_row(
    conn: &Connection,
    source_id: i64,
    root: &Path,
    entry: &TagEntry,
    fingerprint: RowFingerprint,
    saved: Option<&SavedTag>,
) -> Result<i64> {
    #[cfg(test)]
    ENTRY_INDEX_WRITES.with(|writes| {
        if let Some(writes) = writes.borrow_mut().as_mut() { writes.push(entry.key.clone()); }
    });
    let fingerprint = fingerprint.of_file(entry_file_path(entry));
    let tag_id = match saved {
        Some(tag) => {
            if fingerprint.is_none() || fingerprint != tag.fingerprint {
                forget_links(conn, source_id, tag.id)?;
                conn.prepare_cached("DELETE FROM tag_values WHERE source_id = ?1 AND tag_id = ?2")
                    .and_then(|mut statement| statement.execute(params![source_id, tag.id]))
                    .context("forget tag values")?;
            }
            tag.id
        }
        None => insert_unlisted_tag(conn, source_id, &entry.key, RowFingerprint::Unknown)?,
    };
    let rel_path = entry_relative_path(root, entry)
        .map(|path| path_to_display(&path))
        .unwrap_or_default();
    conn.prepare_cached(
        "UPDATE tags SET
            rel_path = ?3, display_path = ?4, group_tag = ?5, group_name = ?6,
            size = ?7, modified_secs = ?8, modified_nanos = ?9, listed = 1
         WHERE source_id = ?1 AND tag_id = ?2",
    )
    .and_then(|mut statement| {
        statement.execute(params![
            source_id,
            tag_id,
            rel_path,
            &entry.display_path,
            i64::from(entry.group_tag),
            entry.group_name.as_deref(),
            fingerprint.map(|fp| fp.size as i64),
            fingerprint.map(|fp| fp.modified_secs as i64),
            fingerprint.map(|fp| i64::from(fp.modified_nanos)),
        ])
    })
    .context("write entry index row")?;
    Ok(tag_id)
}

/// A row for a tag that has none, and its number. Until its entry is written
/// it is not listed: a reference index can know of a tag before the entry
/// index does.
fn insert_unlisted_tag(conn: &Connection, source_id: i64, key: &str, fingerprint: RowFingerprint) -> Result<i64> {
    let fingerprint = fingerprint.of_file(file_key_path(key));
    conn.prepare_cached(
        "INSERT INTO tags (
            source_id, tag_id, key, rel_path, display_path, group_tag,
            size, modified_secs, modified_nanos, listed, links_known
         )
         SELECT ?1, COALESCE(MAX(tag_id), 0) + 1, ?2, '', '', 0, ?3, ?4, ?5, 0, 0
         FROM tags WHERE source_id = ?1
         RETURNING tag_id",
    )
    .and_then(|mut statement| {
        statement.query_row(
            params![
                source_id,
                key,
                fingerprint.map(|fp| fp.size as i64),
                fingerprint.map(|fp| fp.modified_secs as i64),
                fingerprint.map(|fp| i64::from(fp.modified_nanos)),
            ],
            |row| row.get(0),
        )
    })
    .context("insert tag row")
}

/// Remove a tag's row; its links and values go with it.
fn delete_tag_row(conn: &Connection, source_id: i64, key: &str) -> Result<()> {
    conn.prepare_cached("DELETE FROM tags WHERE source_id = ?1 AND key = ?2")
        .and_then(|mut statement| statement.execute(params![source_id, key]))
        .context("delete entry index row")?;
    Ok(())
}

/// Record that a tag's references are not known.
fn forget_links(conn: &Connection, source_id: i64, tag_id: i64) -> Result<()> {
    conn.prepare_cached("DELETE FROM links WHERE source_id = ?1 AND from_id = ?2")
        .and_then(|mut statement| statement.execute(params![source_id, tag_id]))
        .context("clear tag dependency rows")?;
    conn.prepare_cached("UPDATE tags SET links_known = 0 WHERE source_id = ?1 AND tag_id = ?2")
        .and_then(|mut statement| statement.execute(params![source_id, tag_id]))
        .context("clear indexed tag row")?;
    Ok(())
}

/// Take out the rows of tags that are not listed and whose references are not
/// known any more: they were there for the references alone.
fn drop_leftover_rows(conn: &Connection, source_id: i64) -> Result<()> {
    conn.execute("DELETE FROM tags WHERE source_id = ?1 AND listed = 0 AND links_known = 0", params![source_id])
        .context("drop leftover tag rows")?;
    Ok(())
}

/// Record a tag's references, in place of what it had.
fn replace_links<'a>(
    conn: &Connection,
    source_id: i64,
    tag_id: i64,
    deps: impl IntoIterator<Item = TagDependencyRef<'a>>,
) -> Result<()> {
    forget_links(conn, source_id, tag_id)?;
    let mut find = conn
        .prepare_cached("SELECT to_id FROM targets WHERE source_id = ?1 AND group_tag = ?2 AND name = ?3")
        .context("prepare reference target query")?;
    let mut add = conn
        .prepare_cached(
            "INSERT INTO targets (source_id, to_id, group_tag, name)
             SELECT ?1, COALESCE(MAX(to_id), 0) + 1, ?2, ?3 FROM targets WHERE source_id = ?1
             RETURNING to_id",
        )
        .context("prepare reference target insert")?;
    let mut link = conn
        .prepare_cached("INSERT OR IGNORE INTO links (source_id, from_id, to_id) VALUES (?1, ?2, ?3)")
        .context("prepare tag dependency insert")?;
    for dep in deps {
        let group_tag = i64::from(dep.group_tag);
        let known: Option<i64> = find
            .query_row(params![source_id, group_tag, dep.rel_path], |row| row.get(0))
            .optional()
            .context("query reference target")?;
        let to_id = match known {
            Some(to_id) => to_id,
            None => add
                .query_row(params![source_id, group_tag, dep.rel_path], |row| row.get(0))
                .context("insert reference target")?,
        };
        link.execute(params![source_id, tag_id, to_id]).context("insert tag dependency row")?;
    }
    conn.prepare_cached("UPDATE tags SET links_known = 1 WHERE source_id = ?1 AND tag_id = ?2")
        .and_then(|mut statement| statement.execute(params![source_id, tag_id]))
        .context("record indexed tag")?;
    Ok(())
}

/// Record a tag's values, unless it was not read for them.
fn write_values(conn: &Connection, source_id: i64, tag_id: i64, values: &TagValues) -> Result<()> {
    if !values.text.is_read() && values.facts == TagFacts::None {
        return Ok(());
    }
    // Saved before, and let go: the database has it.
    if values.text.is_saved() {
        return Ok(());
    }
    conn.prepare_cached(
        "INSERT INTO tag_values (source_id, tag_id, facts, text) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(source_id, tag_id) DO UPDATE SET facts = excluded.facts, text = excluded.text",
    )
    .and_then(|mut statement| {
        statement.execute(params![source_id, tag_id, facts_to_blob(&values.facts), values.text.to_blob()])
    })
    .context("write tag values")?;
    Ok(())
}

/// Load a previously saved index for `game`. Returns `None` if no file exists,
/// it can't be parsed, or it was saved for a different `root` folder (the keys
/// are absolute paths, so the index is only valid for its original root).
pub fn load_entry_index(game: &str, root: &Path) -> Option<Vec<TagEntry>> {
    flush_index_row_writes();
    if let Some((entries, _)) = load_entry_index_from_db(game, root, false) {
        return (!entries.is_empty()).then_some(entries);
    }
    let value = load_legacy_entry_index_value(game, root)?;
    let (entries, fingerprints) = parse_entry_index(root, &value)?;
    if migrate_legacy_entry_index(game, root, &entries, &fingerprints).is_ok() {
        mark_legacy_imported(game, root, LegacyIndex::Entries);
    }
    (!entries.is_empty()).then_some(entries)
}

/// Reconciles cached fingerprints with disk without parsing unchanged tags.
/// The returned entries remain sorted and keyed exactly like a full scan.
pub fn refresh_entry_index(
    game: &str,
    root: &Path,
    names: &TagNameIndex,
) -> Result<EntryIndexRefresh> {
    refresh_entry_index_with_progress(game, root, names, &|_| Ok(()))
}

/// Refreshes metadata with cooperative cancellation and file-count progress.
/// Returning an error from the callback abandons the scan without saving it.
pub fn refresh_entry_index_with_progress(
    game: &str,
    root: &Path,
    names: &TagNameIndex,
    progress: &(impl Fn(EntryIndexScanProgress) -> Result<()> + Sync),
) -> Result<EntryIndexRefresh> {
    progress(EntryIndexScanProgress::default())?;
    flush_index_row_writes();
    let (cached_entries, cached_fingerprints) = load_entry_index_from_db(game, root, true)
        .or_else(|| {
            let value = load_legacy_entry_index_value(game, root)?;
            let parsed = parse_entry_index(root, &value)?;
            if migrate_legacy_entry_index(game, root, &parsed.0, &parsed.1).is_ok() {
                mark_legacy_imported(game, root, LegacyIndex::Entries);
            }
            Some(parsed)
        })
        .unwrap_or_default();
    let known_non_tags = load_non_tags(game, root);
    let (refresh, non_tags) = refresh_entry_index_remembering_non_tags(
        root,
        names,
        &cached_entries,
        &cached_fingerprints,
        &known_non_tags,
        progress,
    )?;
    // Best effort: a failure only means the next refresh opens those files
    // again, which is what it did before any were remembered.
    if non_tags != known_non_tags {
        let _ = save_non_tags(game, root, &non_tags);
    }
    Ok(refresh)
}

/// The files under `root` the last refresh found were not tags, by relative
/// path as spelled, with the fingerprint each had then.
///
/// Whether a file is a tag is decided from its header (and, for Halo 5, its
/// extension), never from the definitions, so a file whose fingerprint has
/// not changed is still not a tag. Without this every refresh opened every
/// non-tag file under the root again.
fn load_non_tags(game: &str, root: &Path) -> HashMap<String, EntryFingerprint> {
    let Ok(conn) = open_index_db() else {
        return HashMap::new();
    };
    let Ok(Some(source_id)) = source_id(&conn, game, root) else {
        return HashMap::new();
    };
    let Ok(mut statement) =
        conn.prepare("SELECT rel_path, size, modified_secs, modified_nanos FROM non_tags WHERE source_id = ?1")
    else {
        return HashMap::new();
    };
    let Ok(rows) = statement.query_map(params![source_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?, row.get::<_, i64>(3)?))
    }) else {
        return HashMap::new();
    };
    // A corrupt row is dropped: its file is simply probed again.
    rows.filter_map(Result::ok)
        .filter_map(|(rel_path, size, modified_secs, modified_nanos)| {
            Some((
                rel_path,
                EntryFingerprint {
                    size: u64::try_from(size).ok()?,
                    modified_secs: u64::try_from(modified_secs).ok()?,
                    modified_nanos: u32::try_from(modified_nanos).ok()?,
                },
            ))
        })
        .collect()
}

/// Replace the non-tag files remembered for `root` (see [`load_non_tags`]).
/// A folder with no index yet is left without one, as a single row is.
fn save_non_tags(game: &str, root: &Path, non_tags: &HashMap<String, EntryFingerprint>) -> Result<()> {
    let mut conn = open_index_db()?;
    let Some(source_id) = source_id(&conn, game, root)? else {
        return Ok(());
    };
    let tx = conn.transaction().context("begin non-tag index transaction")?;
    tx.execute("DELETE FROM non_tags WHERE source_id = ?1", params![source_id])
        .context("clear non-tag index rows")?;
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO non_tags (source_id, rel_path, size, modified_secs, modified_nanos)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .context("prepare non-tag index insert")?;
        for (rel_path, fingerprint) in non_tags {
            // SQLite integers are signed; a value past their range is not
            // worth remembering, and the file is probed again next time.
            let (Ok(size), Ok(modified_secs)) =
                (i64::try_from(fingerprint.size), i64::try_from(fingerprint.modified_secs))
            else {
                continue;
            };
            insert
                .execute(params![source_id, rel_path, size, modified_secs, i64::from(fingerprint.modified_nanos)])
                .context("insert non-tag index row")?;
        }
    }
    tx.commit().context("commit non-tag index transaction")
}

/// A legacy JSON index the database can take over from.
#[derive(Clone, Copy)]
enum LegacyIndex {
    Entries,
    ReverseDependencies,
}

impl LegacyIndex {
    fn kind(self) -> &'static str {
        match self {
            Self::Entries => "entries",
            Self::ReverseDependencies => "reverse_dependencies",
        }
    }
}

/// Whether `root`'s legacy JSON `index` was imported already. The JSON files
/// are never deleted (Genesis may still be writing its own), so without this
/// a root whose rows went (a schema version raise, a reverse index never
/// saved because tags were missing) read a JSON of any age back in as its
/// current, complete index.
fn legacy_imported(game: &str, root: &Path, index: LegacyIndex) -> bool {
    let Ok(conn) = open_index_db() else {
        return false;
    };
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM legacy_imports WHERE game = ?1 AND root_key = ?2 AND kind = ?3)",
        params![game, cache_root_key(root), index.kind()],
        |row| row.get(0),
    )
    .unwrap_or(false)
}

/// Record that `root`'s legacy JSON `index` is in the database, so it is
/// never read again; see [`legacy_imported`].
fn mark_legacy_imported(game: &str, root: &Path, index: LegacyIndex) {
    if let Ok(conn) = open_index_db() {
        let _ = conn.execute(
            "INSERT OR IGNORE INTO legacy_imports (game, root_key, kind) VALUES (?1, ?2, ?3)",
            params![game, cache_root_key(root), index.kind()],
        );
    }
}

fn load_legacy_entry_index_value(game: &str, root: &Path) -> Option<serde_json::Value> {
    if legacy_imported(game, root, LegacyIndex::Entries) {
        return None;
    }
    let text = std::fs::read_to_string(index_path(game))
        .or_else(|_| std::fs::read_to_string(legacy_index_path(game)))
        .ok()?;
    serde_json::from_str(&text).ok()
}

fn parse_entry_index(
    root: &Path,
    value: &serde_json::Value,
) -> Option<(Vec<TagEntry>, HashMap<String, EntryFingerprint>)> {
    let saved_root = value.get("root").and_then(|v| v.as_str())?;
    if cache_root_str_key(saved_root) != cache_root_key(root) {
        return None;
    }

    let items = value.get("entries")?.as_array()?;
    let mut entries = Vec::with_capacity(items.len());
    let mut fingerprints = HashMap::new();
    for item in items {
        // A corrupt row is skipped, not fatal, as in the database: its file
        // is still on disk, so the next refresh finds it again.
        let Some(entry) = entry_from_index_item(item) else {
            continue;
        };
        if let Some(rel_path) = index_item_relative_path(root, item, &entry)
            && let Some(fingerprint) = fingerprint_from_index_item(item)
        {
            fingerprints.insert(normalize_rel_path(&rel_path), fingerprint);
        }
        entries.push(entry);
    }
    entries.sort_by_cached_key(|entry| natural_key(&entry.display_path));
    Some((entries, fingerprints))
}

/// Whether `error` says a file is gone, rather than there but unreadable.
fn is_not_found(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound)
    })
}

fn entry_from_index_item(item: &serde_json::Value) -> Option<TagEntry> {
    let key = item.get("key")?.as_str()?.to_owned();
    // The JSON index wrote display paths with `/`, before they were tag paths.
    let display_path = item.get("display_path")?.as_str()?.replace('/', "\\");
    // A value too wide for a group tag is corrupt, not some other group.
    let group_tag = u32::try_from(item.get("group_tag")?.as_u64()?).ok()?;
    let group_name = item
        .get("group_name")
        .and_then(|v| v.as_str())
        .map(crate::core::source::intern_group_name);
    let location = {
        let abs = file_key_path(&key)?;
        TagEntryLocation::LooseFile(abs.to_path_buf())
    };
    Some(TagEntry {
        key,
        display_path,
        group_tag,
        group_name,
        location,
    })
}

fn fingerprint_from_index_item(item: &serde_json::Value) -> Option<EntryFingerprint> {
    Some(EntryFingerprint {
        size: item.get("size")?.as_u64()?,
        modified_secs: item.get("modified_secs")?.as_u64()?,
        modified_nanos: u32::try_from(item.get("modified_nanos")?.as_u64()?).ok()?,
    })
}

fn index_item_relative_path(
    root: &Path,
    item: &serde_json::Value,
    entry: &TagEntry,
) -> Option<PathBuf> {
    item.get("rel_path")
        .and_then(|value| value.as_str())
        .filter(|rel| !rel.is_empty())
        .map(PathBuf::from)
        .or_else(|| entry_relative_path(root, entry))
}

/// One worker's slice of a refresh: each file it looked at, by normalized
/// relative path, and the entry it resolved to when the file is a tag.
///
/// The path is carried even for a non-tag, because "every file that is still
/// there" is what decides which cached entries were removed. A file that is
/// not a tag also carries its path as spelled on disk and its fingerprint, for
/// the next refresh to skip it while it is unchanged.
type ResolvedFiles = Vec<(String, Option<TagEntry>, bool, Option<(String, EntryFingerprint)>)>;

/// A refresh's cached entries, keyed by relative path as spelled and
/// without case, beside the relative paths the walk found.
#[derive(Clone, Copy)]
struct CachedEntries<'a> {
    by_rel: &'a HashMap<String, &'a TagEntry>,
    by_folded: &'a HashMap<String, Vec<&'a String>>,
    walked: &'a HashSet<String>,
}

impl<'a> CachedEntries<'a> {
    /// The cached entry the walked file at `rel` stands for: the one spelled
    /// as it is, else one spelled in another case whose own spelling was not
    /// walked, which is a case-insensitive file system showing a saved
    /// entry's file re-spelled (the merge re-keys it). A cached spelling that
    /// is on disk too is a sibling, never this file.
    fn entry_for(self, rel: &str) -> Option<(&'a String, &'a TagEntry)> {
        if let Some((path, &entry)) = self.by_rel.get_key_value(rel) {
            return Some((path, entry));
        }
        self.by_folded
            .get(&rel.to_ascii_lowercase())?
            .iter()
            .find(|spelling| !self.walked.contains(spelling.as_str()))
            .and_then(|spelling| self.by_rel.get_key_value(spelling.as_str()))
            .map(|(path, &entry)| (path, entry))
    }
}

/// [`refresh_entry_index_remembering_non_tags`] with nothing remembered:
/// the shape the refresh tests drive it in.
#[cfg(test)]
fn refresh_entry_index_from_cache_with_progress(
    root: &Path,
    names: &TagNameIndex,
    cached_entries: &[TagEntry],
    cached_fingerprints: &HashMap<String, EntryFingerprint>,
    progress: &(impl Fn(EntryIndexScanProgress) -> Result<()> + Sync),
) -> Result<EntryIndexRefresh> {
    refresh_entry_index_remembering_non_tags(
        root,
        names,
        cached_entries,
        cached_fingerprints,
        &HashMap::new(),
        progress,
    )
    .map(|(refresh, _)| refresh)
}

/// The refresh, skipping files `known_non_tags` says were not tags and have
/// not changed since. Also returns every file it found is not a tag, by
/// relative path as spelled, with its fingerprint.
fn refresh_entry_index_remembering_non_tags(
    root: &Path,
    names: &TagNameIndex,
    cached_entries: &[TagEntry],
    cached_fingerprints: &HashMap<String, EntryFingerprint>,
    known_non_tags: &HashMap<String, EntryFingerprint>,
    progress: &(impl Fn(EntryIndexScanProgress) -> Result<()> + Sync),
) -> Result<(EntryIndexRefresh, HashMap<String, EntryFingerprint>)> {
    // Keyed by the relative path as spelled: on a case-sensitive file system
    // two files differing only in letter case are two tags, and keyed
    // without case one of them displaced the other, whose row was then
    // deleted and re-added on every refresh.
    let cached_by_rel = cached_entries
        .iter()
        .filter_map(|entry| {
            Some((
                path_to_display(&entry_relative_path(root, entry)?),
                entry,
            ))
        })
        .collect::<HashMap<_, _>>();
    let mut cached_by_folded: HashMap<String, Vec<&String>> = HashMap::new();
    for rel in cached_by_rel.keys() {
        cached_by_folded.entry(rel.to_ascii_lowercase()).or_default().push(rel);
    }
    for spellings in cached_by_folded.values_mut() {
        spellings.sort_unstable();
    }

    // Walking is one directory tree and stays sequential; deciding what each
    // file is does not have to be.
    //
    // This runs on every open of every loose editing kit, and it is a `stat`
    // per file plus a header read for anything that has changed — tens of
    // thousands of round trips for a full MCC kit. A from-scratch scan has
    // always fanned those out across every core (`scan_folder_subtree_entries_
    // with_progress`); the incremental refresh, which is the one that runs far
    // more often, did them one at a time.
    let mut paths = Vec::new();
    for item in WalkDir::new(root).follow_links(false).into_iter().filter_entry(|item| !crate::core::source::is_hidden_folder(item)) {
        progress(EntryIndexScanProgress { processed: paths.len(), total: 0, matched: 0 })?;
        let Some(item) = crate::core::source::walk_item(item)? else {
            continue;
        };
        if !crate::core::source::is_probed_file(&item) {
            continue;
        }
        paths.push(item.into_path());
    }

    let walked: HashSet<String> = paths
        .iter()
        .map(|path| path_to_display(path.strip_prefix(root).unwrap_or(path.as_path())))
        .collect();

    let worker_count = std::thread::available_parallelism()
        .map(|count| count.get().saturating_sub(2).max(1))
        .unwrap_or(1);
    #[cfg(test)]
    let worker_count = ENTRY_REFRESH_WORKERS.with(std::cell::Cell::get).unwrap_or(worker_count);
    let added = AtomicUsize::new(0);
    let updated = AtomicUsize::new(0);
    let checked = AtomicUsize::new(0);
    let total = paths.len();

    // Each worker returns its slice in the order it walked, so the merged list
    // is deterministic before the sort below rather than dependent on which
    // thread finished first.
    #[cfg(test)]
    let file_checks = ENTRY_REFRESH_FILE_CHECKS.with(|checks| checks.borrow().clone());
    let cache = CachedEntries { by_rel: &cached_by_rel, by_folded: &cached_by_folded, walked: &walked };
    let chunks: Vec<ResolvedFiles> = super::tree::parallel_file_pass(&paths, worker_count, "entry index refresh", |chunk| -> Result<ResolvedFiles> {
        let mut resolved = Vec::with_capacity(chunk.len());
        for path in chunk {
            let processed = checked.fetch_add(1, Ordering::Relaxed);
            progress(EntryIndexScanProgress { processed, total, matched: 0 })?;
            let rel = path.strip_prefix(root).unwrap_or(path.as_path());
            let rel_exact = path_to_display(rel);
            // Fingerprints are filed without case.
            let rel_key = rel_exact.to_ascii_lowercase();
            let cached = cache.entry_for(&rel_exact);
            // Where the result is filed: the cached entry it stands
            // for, so the merge below knows which one it replaced.
            let slot = cached.map_or_else(|| rel_exact.clone(), |(spelling, _)| spelling.clone());
            // A file that vanished since the walk is left out. If a known
            // file is only locked or unreadable, keep its last good entry
            // and retry the fingerprint at the next refresh.
            #[cfg(test)]
            if let Some(checks) = &file_checks { checks.fetch_add(1, Ordering::Relaxed); }
            let fingerprint = match file_fingerprint(path) {
                Ok(fingerprint) => fingerprint,
                Err(error) if cached.is_some() && crate::core::source::skippable_file_error(&error) && !is_not_found(&error) => {
                    resolved.push((slot, cached.map(|(_, entry)| entry.clone()), false, None));
                    continue;
                }
                Err(error) if crate::core::source::skippable_file_error(&error) => continue,
                Err(error) => return Err(error),
            };
            // Matched ignoring case, but reused only when its key is
            // spelled as the file is now. A saved entry whose folder
            // differs in case (an earlier move can leave one) would
            // otherwise keep that spelling for good: Windows still finds
            // the file, so nothing ever corrected it, and every move's
            // check against the disk disagreed.
            if let (Some((_, cached)), Some(current)) = (cached, fingerprint.as_ref())
                && cached_fingerprints
                    .get(&rel_key)
                    .is_some_and(|cached_fp| cached_fp == current)
                // Exactly, separators too: a root typed with `/` and
                // one with `\` share a saved index on Windows, and a
                // key reused in the other spelling gave the file a
                // second key beside the one the browser builds.
                && cached.key == crate::core::tag_key::file_entry_key(path)
            {
                // The file is unchanged, but the names it was saved
                // under may not be: a session that fell back to
                // cross-game names, or a definitions update. A classic
                // kit picks a tag's layout by its group name, so a
                // stale one broke every read of it. Worked out again
                // from the group tag, which needs no read.
                let mut entry = cached.clone();
                entry.group_name = crate::core::source::indexed_group_name(names, entry.group_tag);
                entry.display_path = display_path_with_friendly_extension(rel, entry.group_tag, names);
                resolved.push((slot, Some(entry), false, None));
                continue;
            }
            // A file that was not a tag last time and has not changed
            // since is still not one: its header decides, nothing else.
            if cached.is_none()
                && let Some(current) = fingerprint
                && known_non_tags.get(&rel_exact) == Some(&current)
            {
                resolved.push((slot, None, false, Some((rel_exact, current))));
                continue;
            }
            let known = cached.is_some();
            let probed = match super::tree::loose_entry_from_walk(root, path, names) {
                Ok(Some(entry)) => Some(entry),
                // The file can be truncated between the length check and
                // read_exact. Never turn an incomplete read into a deletion
                // or persist a negative fingerprint for it.
                Err(error) if error.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::UnexpectedEof) =>
                {
                    resolved.push((slot, cached.map(|(_, entry)| entry.clone()), false, None));
                    continue;
                }
                Ok(None) if known => {
                    // The header probe needs 64 bytes. Keep the previous
                    // entry across a short or changing file. If the path
                    // disappeared altogether, the walk must drop it.
                    match file_fingerprint(path) {
                        Err(error) if is_not_found(&error) => continue,
                        Ok(Some(after)) if after.size >= 64 && Some(after) == fingerprint => None,
                        _ => {
                            resolved.push((slot, cached.map(|(_, entry)| entry.clone()), false, None));
                            continue;
                        }
                    }
                }
                Ok(None) => None,
                // A known tag that is there but can't be opened is
                // usually being saved by a tool right now: it keeps
                // its entry and old fingerprint, so the next refresh
                // reads it again, rather than counting as deleted.
                Err(error) if known && crate::core::source::skippable_file_error(&error) && !is_not_found(&error) => {
                    resolved.push((slot, cached.map(|(_, entry)| entry.clone()), false, None));
                    continue;
                }
                Err(error) if crate::core::source::skippable_file_error(&error) => continue,
                Err(error) => return Err(error),
            };
            match probed {
                Some(entry) => {
                    if known {
                        updated.fetch_add(1, Ordering::Relaxed);
                    } else {
                        added.fetch_add(1, Ordering::Relaxed);
                    }
                    resolved.push((slot, Some(entry), true, None));
                }
                None => {
                    if known {
                        updated.fetch_add(1, Ordering::Relaxed);
                    }
                    resolved.push((slot, None, known, fingerprint.map(|current| (rel_exact, current))));
                }
            }
        }
        Ok(resolved)
    })?;
    progress(EntryIndexScanProgress { processed: total, total, matched: 0 })?;

    let mut seen = HashSet::with_capacity(paths.len());
    // Each entry with whether it changed; split once sorted, so `touched`
    // can name positions in the final list instead of copying entries.
    let mut entries: Vec<(TagEntry, bool)> = Vec::with_capacity(paths.len());
    let mut removed_keys = Vec::new();
    let mut non_tags = HashMap::new();
    for chunk in chunks {
        for (rel_key, entry, changed, non_tag) in chunk {
            if let Some((rel_path, fingerprint)) = non_tag {
                non_tags.insert(rel_path, fingerprint);
            }
            match entry {
                Some(entry) => {
                    if changed {
                        // A key re-spelled to match the disk is a new row:
                        // the old spelling's row and references must go, or
                        // they stay beside it (keys compare exactly).
                        if let Some(cached) = cached_by_rel.get(&rel_key)
                            && cached.key != entry.key
                        {
                            removed_keys.push(cached.key.clone());
                        }
                    }
                    entries.push((entry, changed));
                }
                // Was a tag, is not one now.
                None if changed => {
                    if let Some(cached) = cached_by_rel.get(&rel_key) {
                        removed_keys.push(cached.key.clone());
                    }
                }
                None => {}
            }
            seen.insert(rel_key);
        }
    }
    let added = added.load(Ordering::Relaxed);
    let updated = updated.load(Ordering::Relaxed);

    // `removed` counts files that are gone, as it always has (a file that
    // stopped being a tag is counted under `updated`); `removed_keys` carries
    // both, since both lose their index rows.
    let before = removed_keys.len();
    removed_keys.extend(
        cached_by_rel
            .iter()
            .filter(|(rel_path, _)| !seen.contains(*rel_path))
            .map(|(_, entry)| entry.key.clone()),
    );
    let removed = removed_keys.len() - before;
    // A cached file entry not under `root` as spelled (the same kit opened
    // through a symlink, `/var` for `/private/var`, or another letter case
    // on Windows) shares this index source but is never matched above. Its
    // file is probed again under this spelling, so the old row goes; left,
    // it stayed in the database for good and listed every tag twice.
    removed_keys.extend(
        cached_entries
            .iter()
            .filter(|entry| entry_file_path(entry).is_some() && entry_relative_path(root, entry).is_none())
            .map(|entry| entry.key.clone()),
    );
    entries.sort_by_cached_key(|(entry, _)| natural_key(&entry.display_path));
    let touched: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, (_, changed))| changed.then_some(index))
        .collect();
    let entries: Vec<TagEntry> = entries.into_iter().map(|(entry, _)| entry).collect();
    // Compared as sets: the database returns its rows in SQLite's NOCASE
    // order, which disagrees with `natural_key` wherever a `\` meets a lower
    // byte, so a positional comparison reported a change on every refresh of
    // an unchanged kit.
    let changed = added > 0
        || updated > 0
        || removed > 0
        || entries.len() != cached_entries.len()
        || {
            // Names count too: an unchanged file's are worked out again
            // above, and a corrected one has to reach the saved index.
            let cached: HashMap<&str, (u32, Option<&str>, &str)> = cached_entries
                .iter()
                .map(|entry| (entry.key.as_str(), (entry.group_tag, entry.group_name.as_deref(), entry.display_path.as_str())))
                .collect();
            entries.iter().any(|entry| {
                cached.get(entry.key.as_str())
                    != Some(&(entry.group_tag, entry.group_name.as_deref(), entry.display_path.as_str()))
            })
        };

    Ok((
        EntryIndexRefresh {
            entries,
            changed,
            added,
            updated,
            removed,
            touched,
            removed_keys,
            touched_dependencies: Vec::new(),
            errors: Vec::new(),
        },
        non_tags,
    ))
}

fn entry_file_path(entry: &TagEntry) -> Option<&Path> {
    match &entry.location {
        TagEntryLocation::LooseFile(path) => Some(path.as_path()),
        TagEntryLocation::Monolithic { .. }
        | TagEntryLocation::Container { .. }
        | TagEntryLocation::NewContainer { .. } => None,
    }
}

fn entry_relative_path(root: &Path, entry: &TagEntry) -> Option<PathBuf> {
    entry_file_path(entry)?
        .strip_prefix(root)
        .ok()
        .map(Path::to_path_buf)
}

/// The key a tag file's fingerprint is filed under: its tag path relative to
/// the root, without case.
fn normalize_rel_path(path: &Path) -> String {
    path_to_display(path).to_ascii_lowercase()
}

fn file_fingerprint(path: &Path) -> Result<Option<EntryFingerprint>> {
    let metadata = std::fs::metadata(path)?;
    let Ok(modified) = metadata.modified() else {
        return Ok(None);
    };
    let Ok(duration) = modified.duration_since(UNIX_EPOCH) else {
        return Ok(None);
    };
    Ok(Some(EntryFingerprint {
        size: metadata.len(),
        modified_secs: duration.as_secs(),
        modified_nanos: duration.subsec_nanos(),
    }))
}

/// Persists a source-scoped dependency index atomically.
pub fn save_reverse_dependency_index(
    game: &str,
    root: &Path,
    index: &TagDependencies,
) -> Result<()> {
    save_reverse_dependency_index_to_db(game, root, index, RowFingerprint::Current)
}

/// Persist only the rows this worker read. Rows written by a save or a
/// refresh while the build was running are left alone.
pub(crate) fn save_reference_rows(
    game: &str, root: &Path, index: &TagDependencies, read: &[(&TagEntry, ReadStamp)], stop: &std::sync::atomic::AtomicBool,
) -> Result<()> {
    if read.is_empty() || stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    flush_index_row_writes();
    let mut conn = open_index_db()?;
    let tx = write_transaction(&mut conn)?;
    let source_id = ensure_source_id(&tx, game, root)?;
    let saved = saved_tags(&tx, source_id)?;
    for (entry, stamp) in read {
        if stop.load(Ordering::Relaxed) {
            return Ok(()); // roll back
        }
        if !stamp.still_current(entry) {
            continue;
        }
        let tag_id = match saved.get(&entry.key) {
            Some(tag) if tag.fingerprint == stamp.0 => tag.id,
            // Don't advance entry metadata or validate field values with
            // a reference-only read. The next refresh owns this row.
            Some(_) => continue,
            None => insert_unlisted_tag(&tx, source_id, &entry.key, RowFingerprint::Stamped(*stamp))?,
        };
        replace_links(&tx, source_id, tag_id, index.dependencies_of(&entry.key))?;
    }
    if !stop.load(Ordering::Relaxed) {
        tx.commit().context("commit reference index rows")?;
    }
    Ok(())
}

/// The saved dependency index of `root`, if it has one: only the tags whose
/// file did not change since their references were read. The others are as good
/// as not read, and are read by the refresh, or by a full build that starts
/// from this.
pub fn load_reverse_dependency_index(game: &str, root: &Path) -> Option<TagDependencies> {
    load_reverse_dependency_index_for_build(game, root, &std::sync::atomic::AtomicBool::new(false))
}

pub(crate) fn load_reverse_dependency_index_for_build(
    game: &str, root: &Path, stop: &std::sync::atomic::AtomicBool,
) -> Option<TagDependencies> {
    if stop.load(Ordering::Relaxed) {
        return None;
    }
    flush_index_row_writes();
    if let Some(index) = load_reverse_dependency_index_from_db(game, root, stop) {
        return Some(index);
    }
    if stop.load(Ordering::Relaxed) || legacy_imported(game, root, LegacyIndex::ReverseDependencies) {
        return None;
    }
    let index = load_reverse_dependency_index_from_json(game, root)?;
    // The JSON does not say which state of the files it was read from: a tag
    // is believed only where the entry index has its fingerprint.
    save_reverse_dependency_index_to_db(game, root, &index, RowFingerprint::Unknown).ok()?;
    mark_legacy_imported(game, root, LegacyIndex::ReverseDependencies);
    load_reverse_dependency_index_from_db(game, root, stop)
}

fn load_reverse_dependency_index_from_json(
    game: &str,
    root: &Path,
) -> Option<TagDependencies> {
    let text = std::fs::read_to_string(reverse_dependency_index_path(game)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    if value.get("version").and_then(|v| v.as_u64())? != 1 {
        return None;
    }
    let saved_root = value.get("root").and_then(|v| v.as_str())?;
    if cache_root_str_key(saved_root) != cache_root_key(root) {
        return None;
    }
    let mut tags = Vec::new();
    for item in value.get("tags")?.as_array()? {
        let key = item.get("key")?.as_str()?.to_owned();
        let deps = item
            .get("dependencies")?
            .as_array()?
            .iter()
            .filter_map(|dep| {
                Some(TagDependency {
                    group_tag: u32::try_from(dep.get("group_tag")?.as_u64()?).ok()?,
                    rel_path: dep.get("rel_path")?.as_str()?.to_owned(),
                })
            })
            .collect::<Vec<_>>();
        tags.push((key, deps));
    }
    let mut index = TagDependencies::default();
    index.set_many(tags);
    Some(index)
}

pub(super) fn open_index_db() -> Result<Connection> {
    open_index_db_at(&index_db_path())
}

/// The index database at `path`, set up or brought to the layout of this
/// version if it is not.
fn open_index_db_at(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).context("create index db dir")?;
    }
    let mut conn =
        Connection::open(path).with_context(|| format!("open index db {}", path.display()))?;
    // Per connection, so set on every open.
    conn.pragma_update(None, "synchronous", "NORMAL")
        .context("set index db synchronous mode")?;
    conn.pragma_update(None, "foreign_keys", "ON")
        .context("enable index db foreign keys")?;
    // The mode and the tables live in the file: once a file has them, as its
    // `user_version` records, an open skips the lock and the schema batch
    // rather than repeating them every call.
    if index_db_layout(&conn)? != INDEX_DB_LAYOUT {
        set_up_index_db(&mut conn)?;
    }
    Ok(conn)
}

fn index_db_layout(conn: &Connection) -> Result<i64> {
    conn.pragma_query_value(None, "user_version", |row| row.get(0)).context("read index db layout")
}

/// Bring the file to [`INDEX_DB_LAYOUT`]: the tables, and what an older layout
/// has in its own.
fn set_up_index_db(conn: &mut Connection) -> Result<()> {
    // One at a time, whoever asks first; the others then find it done.
    // Switching to WAL also needs the file to itself, and that request can
    // fail at once with "database is locked", busy timeout or not, when another
    // connection is using it; workers opening a fresh database together raced
    // to do it.
    static SETTING_UP: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _alone = SETTING_UP.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // Only when the file is not in WAL mode already (it stays in WAL once
    // switched).
    let journal_mode: String = conn
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .context("read index db journal mode")?;
    if !journal_mode.eq_ignore_ascii_case("wal") {
        conn.pragma_update(None, "journal_mode", "WAL")
            .context("enable index db WAL mode")?;
    }
    let tx = write_transaction(conn)?;
    if index_db_layout(&tx)? == INDEX_DB_LAYOUT {
        return Ok(());
    }
    tx.execute_batch(INDEX_DB_TABLES).context("initialize index db schema")?;
    let has_old_tables: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'entries')",
            [],
            |row| row.get(0),
        )
        .context("look for older index tables")?;
    if has_old_tables {
        tx.execute_batch(MOVE_OLD_TABLES).context("move the index to its new layout")?;
    }
    tx.pragma_update(None, "user_version", INDEX_DB_LAYOUT)
        .context("record index db layout")?;
    tx.commit().context("commit index db layout")?;
    if has_old_tables {
        // Gives the room of the old tables back to the disk. Best effort: a
        // file that stays large works as well, and fills up again.
        let _ = conn.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);");
    }
    Ok(())
}

/// The tables of layout 3. Rows that belong to one tag go with it, and
/// everything goes with its source.
///
/// - `tags`: one row per tag, numbered within its source in list order when a
///   whole source is saved, so that what is filed by number is read in one
///   stream. `listed`: it is part of the entry index; a tag that is not is
///   known to the reference index alone. `links_known`: its references were
///   read from the file of its fingerprint; a tag without any is told apart by
///   it from a tag nobody has read.
/// - `targets`: what is referenced, by group and path in any letter case.
/// - `links`: which tag references which target.
/// - `tag_values`: a tag's facts and its text ([`TagValues`]). No row: not
///   read. `text` is `NULL` for a group whose text is not searched. It comes
///   last, so that the facts are read without following it.
const INDEX_DB_TABLES: &str = r#"
    CREATE TABLE IF NOT EXISTS sources (
        id INTEGER PRIMARY KEY,
        game TEXT NOT NULL,
        root_key TEXT NOT NULL,
        schema_version INTEGER NOT NULL DEFAULT 1,
        updated_at INTEGER NOT NULL DEFAULT 0,
        UNIQUE(game, root_key)
    );
    CREATE TABLE IF NOT EXISTS tags (
        source_id INTEGER NOT NULL,
        tag_id INTEGER NOT NULL,
        key TEXT NOT NULL,
        rel_path TEXT NOT NULL,
        display_path TEXT NOT NULL,
        group_tag INTEGER NOT NULL,
        group_name TEXT,
        size INTEGER,
        modified_secs INTEGER,
        modified_nanos INTEGER,
        listed INTEGER NOT NULL,
        links_known INTEGER NOT NULL,
        PRIMARY KEY(source_id, tag_id),
        UNIQUE(source_id, key),
        FOREIGN KEY(source_id) REFERENCES sources(id) ON DELETE CASCADE
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS targets (
        source_id INTEGER NOT NULL,
        to_id INTEGER NOT NULL,
        group_tag INTEGER NOT NULL,
        name TEXT NOT NULL COLLATE NOCASE,
        PRIMARY KEY(source_id, to_id),
        UNIQUE(source_id, group_tag, name),
        FOREIGN KEY(source_id) REFERENCES sources(id) ON DELETE CASCADE
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS links (
        source_id INTEGER NOT NULL,
        from_id INTEGER NOT NULL,
        to_id INTEGER NOT NULL,
        PRIMARY KEY(source_id, from_id, to_id),
        FOREIGN KEY(source_id, from_id) REFERENCES tags(source_id, tag_id) ON DELETE CASCADE
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS tag_values (
        source_id INTEGER NOT NULL,
        tag_id INTEGER NOT NULL,
        facts BLOB,
        text BLOB,
        PRIMARY KEY(source_id, tag_id),
        FOREIGN KEY(source_id, tag_id) REFERENCES tags(source_id, tag_id) ON DELETE CASCADE
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS non_tags (
        source_id INTEGER NOT NULL,
        rel_path TEXT NOT NULL,
        size INTEGER NOT NULL,
        modified_secs INTEGER NOT NULL,
        modified_nanos INTEGER NOT NULL,
        PRIMARY KEY(source_id, rel_path),
        FOREIGN KEY(source_id) REFERENCES sources(id) ON DELETE CASCADE
    );
    CREATE TABLE IF NOT EXISTS legacy_imports (
        game TEXT NOT NULL,
        root_key TEXT NOT NULL,
        kind TEXT NOT NULL,
        PRIMARY KEY(game, root_key, kind)
    );
"#;

/// Moves entries and references over from layout 2 and below, whose tables
/// `entries`, `dependencies` and `indexed_tags` spelled every key and path out
/// in each row, and drops those. Keys keep their spelling: tabs, recovery files
/// and favorites hold them.
///
/// A source that has rows in both layouts was used by an older version since,
/// which wrote the old tables only: they are the later ones. Rows of an older
/// [`INDEX_SCHEMA_VERSION`] are not moved; nothing reads them.
const MOVE_OLD_TABLES: &str = r#"
    CREATE TABLE IF NOT EXISTS dependencies (
        source_id INTEGER, tag_key TEXT, dep_group_tag INTEGER, dep_rel_path TEXT
    );
    CREATE TABLE IF NOT EXISTS indexed_tags (source_id INTEGER, tag_key TEXT);
    CREATE TEMP TABLE moved AS
        SELECT id FROM sources
        WHERE schema_version = 2
          AND (id IN (SELECT source_id FROM entries) OR id IN (SELECT source_id FROM indexed_tags));
    DELETE FROM tags WHERE source_id IN (SELECT id FROM moved);
    DELETE FROM targets WHERE source_id IN (SELECT id FROM moved);
    INSERT INTO tags (
        source_id, tag_id, key, rel_path, display_path, group_tag, group_name,
        size, modified_secs, modified_nanos, listed, links_known
    )
        SELECT e.source_id,
               row_number() OVER (PARTITION BY e.source_id ORDER BY e.display_path COLLATE NOCASE, e.key),
               e.key, e.rel_path, e.display_path, e.group_tag, e.group_name,
               e.size, e.modified_secs, e.modified_nanos, 1,
               EXISTS(SELECT 1 FROM indexed_tags i WHERE i.source_id = e.source_id AND i.tag_key = e.key)
        FROM entries e JOIN moved ON moved.id = e.source_id;
    INSERT INTO tags (source_id, tag_id, key, rel_path, display_path, group_tag, listed, links_known)
        SELECT i.source_id,
               (SELECT COALESCE(MAX(t.tag_id), 0) FROM tags t WHERE t.source_id = i.source_id)
                   + row_number() OVER (PARTITION BY i.source_id ORDER BY i.tag_key),
               i.tag_key, '', '', 0, 0, 1
        FROM indexed_tags i JOIN moved ON moved.id = i.source_id
        WHERE NOT EXISTS(SELECT 1 FROM entries e WHERE e.source_id = i.source_id AND e.key = i.tag_key);
    INSERT INTO targets (source_id, to_id, group_tag, name)
        SELECT source_id,
               row_number() OVER (PARTITION BY source_id ORDER BY dep_group_tag, name COLLATE NOCASE),
               dep_group_tag, name
        FROM (SELECT d.source_id, d.dep_group_tag, MIN(d.dep_rel_path) AS name
              FROM dependencies d JOIN moved ON moved.id = d.source_id
              GROUP BY d.source_id, d.dep_group_tag, d.dep_rel_path COLLATE NOCASE);
    INSERT OR IGNORE INTO links (source_id, from_id, to_id)
        SELECT d.source_id, t.tag_id, g.to_id
        FROM dependencies d
        JOIN tags t ON t.source_id = d.source_id AND t.key = d.tag_key
        JOIN targets g
            ON g.source_id = d.source_id AND g.group_tag = d.dep_group_tag AND g.name = d.dep_rel_path
        JOIN moved ON moved.id = d.source_id;
    DROP TABLE moved;
    DROP TABLE dependencies;
    DROP TABLE indexed_tags;
    DROP TABLE entries;
"#;

/// What [`set_up_index_db`] has set up in a file, kept in its `user_version`.
/// Raise it whenever the tables change, so files made before the change are
/// brought over.
const INDEX_DB_LAYOUT: i64 = 3;

/// The version of what a source's rows hold. Version 2 stores display and
/// relative paths as tag paths, separated by `\`; version 1 used `/`.
const INDEX_SCHEMA_VERSION: i64 = 2;

/// The saved source for `game` at `root`, when it was saved in this version.
/// Rows from an older one are not read: the next save replaces them.
fn source_id(conn: &Connection, game: &str, root: &Path) -> Result<Option<i64>> {
    let root_key = cache_root_key(root);
    conn.query_row(
        "SELECT id FROM sources WHERE game = ?1 AND root_key = ?2 AND schema_version = ?3",
        params![game, root_key, INDEX_SCHEMA_VERSION],
        |row| row.get(0),
    )
    .optional()
    .context("query index source")
}

fn ensure_source_id(conn: &Connection, game: &str, root: &Path) -> Result<i64> {
    let root_key = cache_root_key(root);
    // An older version's rows go with it: they cascade from the source.
    conn.execute(
        "DELETE FROM sources WHERE game = ?1 AND root_key = ?2 AND schema_version != ?3",
        params![game, root_key, INDEX_SCHEMA_VERSION],
    )
    .context("drop outdated index source")?;
    conn.execute(
        "INSERT INTO sources (game, root_key, schema_version, updated_at)
         VALUES (?1, ?2, ?3, unixepoch())
         ON CONFLICT(game, root_key)
         DO UPDATE SET updated_at = unixepoch()",
        params![game, root_key, INDEX_SCHEMA_VERSION],
    )
    .context("upsert index source")?;
    source_id(conn, game, root)?.context("index source missing after upsert")
}

fn save_entry_index_to_db(
    game: &str,
    root: &Path,
    entries: &[TagEntry],
    fingerprint: impl Fn(&TagEntry) -> RowFingerprint,
) -> Result<()> {
    let mut conn = open_index_db()?;
    let tx = write_transaction(&mut conn)?;
    let source_id = ensure_source_id(&tx, game, root)?;
    let mut saved = saved_tags(&tx, source_id)?;
    for entry in entries {
        let known = saved.remove(&entry.key);
        write_tag_row(&tx, source_id, root, entry, fingerprint(entry), known.as_ref())?;
    }
    // The list is complete: what is left is no tag any more.
    for key in saved.keys() {
        delete_tag_row(&tx, source_id, key)?;
    }
    tx.commit().context("commit entry index transaction")?;
    Ok(())
}

fn load_entry_index_from_db(
    game: &str,
    root: &Path,
    include_fingerprints: bool,
) -> Option<(Vec<TagEntry>, HashMap<String, EntryFingerprint>)> {
    let conn = open_index_db().ok()?;
    load_entry_index_from_conn(&conn, game, root, include_fingerprints)
}

/// The rows saved for `game` at `root` in an open index database.
///
/// Where the source has a reference index, a tag whose references are not
/// known comes without its fingerprint, as a changed one would: the refresh
/// then reads it, which nothing else would do while its file stays as it is.
fn load_entry_index_from_conn(
    conn: &Connection,
    game: &str,
    root: &Path,
    include_fingerprints: bool,
) -> Option<(Vec<TagEntry>, HashMap<String, EntryFingerprint>)> {
    let source_id = source_id(conn, game, root).ok().flatten()?;
    // Browsing needs only the catalogue. Only a refresh needs to compare
    // every path's stamp and retry the entries whose links are unknown.
    let has_references = include_fingerprints && has_reference_index(conn, source_id).ok()?;
    let mut stmt = conn
        .prepare(
            "SELECT key, rel_path, display_path, group_tag, group_name,
                    size, modified_secs, modified_nanos, links_known
             FROM tags
             WHERE source_id = ?1 AND listed = 1
             ORDER BY display_path COLLATE NOCASE, key COLLATE NOCASE",
        )
        .ok()?;
    let rows = stmt
        .query_map(params![source_id], |row| {
            let key: String = row.get(0)?;
            let display_path: String = row.get(2)?;
            let group_tag: i64 = row.get(3)?;
            let group_name = row.get::<_, Option<String>>(4)?.as_deref().map(crate::core::source::intern_group_name);
            let fingerprint = if include_fingerprints {
                let mut rel_path: String = row.get(1)?;
                let stamp = fingerprint_of_row(row, 5)?;
                let links_known: bool = row.get(8)?;
                stamp.filter(|_| links_known || !has_references).map(|stamp| {
                    rel_path.make_ascii_lowercase();
                    (rel_path, stamp)
                })
            } else {
                None
            };
            let location =
                file_key_path(&key).map(|abs| TagEntryLocation::LooseFile(abs.to_path_buf()));
            let group_tag = u32::try_from(group_tag).ok();
            Ok((
                location.zip(group_tag).map(|(location, group_tag)| TagEntry {
                    key,
                    display_path,
                    group_tag,
                    group_name,
                    location,
                }),
                fingerprint,
            ))
        })
        .ok()?;
    let mut entries = Vec::new();
    let mut fingerprints = HashMap::new();
    for row in rows {
        let (entry, fingerprint) = row.ok()?;
        // A row whose key names no file (older New Tag / Blam Import wrote bare
        // display paths) is skipped, not fatal: failing here threw the whole
        // index away over one tag. Its file is still on disk, so the next
        // refresh finds it as added and writes it back with a proper key.
        let Some(entry) = entry else {
            continue;
        };
        if let Some((rel_path, fingerprint)) = fingerprint
            && !rel_path.is_empty()
        {
            fingerprints.insert(rel_path, fingerprint);
        }
        entries.push(entry);
    }
    // SQL's NOCASE order is not the natural order every source keeps its
    // entries in (a separator sorts differently), and `insert_entry_sorted`
    // relies on that order to put a new tag beside its neighbours.
    entries.sort_by_cached_key(|entry| natural_key(&entry.display_path));
    Some((entries, fingerprints))
}

/// `fingerprint` is for the tags the entry index does not have; the others
/// keep theirs.
fn save_reverse_dependency_index_to_db(
    game: &str,
    root: &Path,
    index: &TagDependencies,
    fingerprint: RowFingerprint,
) -> Result<()> {
    let mut conn = open_index_db()?;
    let tx = write_transaction(&mut conn)?;
    let source_id = ensure_source_id(&tx, game, root)?;
    tx.execute("DELETE FROM links WHERE source_id = ?1", params![source_id])
        .context("clear reverse dependency rows")?;
    tx.execute("DELETE FROM targets WHERE source_id = ?1", params![source_id])
        .context("clear reference targets")?;
    tx.execute("UPDATE tags SET links_known = 0 WHERE source_id = ?1 AND links_known = 1", params![source_id])
        .context("clear indexed tag rows")?;

    // By number, so that the links are written in the order they are kept.
    let saved = saved_tags(&tx, source_id)?;
    let mut tags = Vec::with_capacity(index.len());
    for (key, deps) in index.tags() {
        let tag_id = match saved.get(key) {
            Some(tag) => tag.id,
            None => insert_unlisted_tag(&tx, source_id, key, fingerprint)?,
        };
        tags.push((tag_id, deps));
    }
    tags.sort_unstable_by_key(|&(tag_id, _)| tag_id);
    {
        let mut known = tx
            .prepare("UPDATE tags SET links_known = 1 WHERE source_id = ?1 AND tag_id = ?2")
            .context("prepare indexed tag update")?;
        let mut target = tx
            .prepare("INSERT INTO targets (source_id, to_id, group_tag, name) VALUES (?1, ?2, ?3, ?4)")
            .context("prepare reference target insert")?;
        let mut link = tx
            .prepare("INSERT INTO links (source_id, from_id, to_id) VALUES (?1, ?2, ?3)")
            .context("prepare reverse dependency insert")?;
        // The index has one spelling per target, whichever tag it is asked
        // through.
        let mut numbers: HashMap<TargetName<'_>, i64> = HashMap::new();
        for (tag_id, deps) in tags {
            known.execute(params![source_id, tag_id]).context("record indexed tag")?;
            for dep in deps {
                let next = numbers.len() as i64 + 1;
                let to_id = *numbers.entry((dep.group_tag, dep.rel_path)).or_insert(next);
                if to_id == next {
                    target
                        .execute(params![source_id, to_id, i64::from(dep.group_tag), dep.rel_path])
                        .context("insert reference target")?;
                }
                link.execute(params![source_id, tag_id, to_id]).context("insert reverse dependency row")?;
            }
        }
    }
    drop_leftover_rows(&tx, source_id)?;
    tx.commit()
        .context("commit reverse dependency index transaction")?;
    Ok(())
}

/// A referenced tag: its group and its path.
type TargetName<'a> = (u32, &'a str);

fn load_reverse_dependency_index_from_db(
    game: &str,
    root: &Path,
    stop: &std::sync::atomic::AtomicBool,
) -> Option<TagDependencies> {
    let mut database = open_index_db().ok()?;
    // Fingerprints, links and targets must describe one database snapshot.
    let conn = database.transaction().ok()?;
    let source_id = source_id(&conn, game, root).ok().flatten()?;
    let mut tags = conn
        .prepare(&format!("SELECT {SAVED_TAG}, key FROM tags WHERE source_id = ?1 AND links_known = 1"))
        .ok()?
        .query_map(params![source_id], |row| Ok((SavedTag::of_row(row)?, row.get::<_, String>(5)?)))
        .ok()?
        .collect::<rusqlite::Result<Vec<_>>>()
        .ok()?;
    if tags.is_empty() {
        return None;
    }
    // A tag nobody has a fingerprint of is believed only while its file is not
    // there either: nothing on disk says otherwise, and the refresh decides.
    let paths: Vec<PathBuf> =
        tags.iter().map(|(_, key)| file_key_path(key).map(Path::to_path_buf).unwrap_or_default()).collect();
    let workers = std::thread::available_parallelism().map_or(1, |count| count.get().saturating_sub(2).max(1));
    let now = super::tree::parallel_file_pass(&paths, workers, "reference index check", |chunk| {
        chunk.iter().map(|path| {
            if stop.load(Ordering::Relaxed) {
                anyhow::bail!("reference index check stopped");
            }
            Ok(file_fingerprint(path).ok().flatten())
        }).collect::<Result<Vec<_>>>()
    })
    .ok()?;
    let mut now = now.into_iter().flatten();
    tags.retain(|(tag, _)| now.next().is_some_and(|current| current == tag.fingerprint));

    let mut references: HashMap<i64, Vec<TagDependency>> =
        tags.iter().map(|(tag, _)| (tag.id, Vec::new())).collect();
    let mut targets: HashMap<i64, (u32, String)> = HashMap::new();
    let mut statement =
        conn.prepare("SELECT to_id, group_tag, name FROM targets WHERE source_id = ?1").ok()?;
    let rows = statement
        .query_map(params![source_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?))
        })
        .ok()?;
    for row in rows {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let (to_id, group_tag, name) = row.ok()?;
        // A group tag out of range is a corrupt row, not some other group.
        if let Ok(group_tag) = u32::try_from(group_tag) {
            targets.insert(to_id, (group_tag, name));
        }
    }
    let mut statement = conn.prepare("SELECT from_id, to_id FROM links WHERE source_id = ?1").ok()?;
    let rows = statement
        .query_map(params![source_id], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
        .ok()?;
    for row in rows {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let (from_id, to_id) = row.ok()?;
        if let (Some(deps), Some((group_tag, name))) = (references.get_mut(&from_id), targets.get(&to_id)) {
            deps.push(TagDependency { group_tag: *group_tag, rel_path: name.clone() });
        }
    }
    let mut index = TagDependencies::default();
    index.set_many(tags.into_iter().map(|(tag, key)| (key, references.remove(&tag.id).unwrap_or_default())));
    Some(index)
}

#[cfg(test)]
mod tests {
    //! The index's save, load, refresh and row writes against throwaway
    //! folders and games, and the saved spelling of every entry key and index
    //! root key, checked against fixed strings and the synthetic samples in
    //! `testdata/compat`.
    //!
    //! These strings are a file format: sessions, keyword sidecars, favourites, the
    //! duplicate ledger and the index database all store them. A typed key has to
    //! write exactly these bytes, or every one of those files stops finding its
    //! tags. Each golden is a literal, so a change to how a key is built fails here.

    use crate::core::format::TagNameIndexExt as _;
    use super::*;
    use crate::core::source::test_support::*;
    use std::fs;

    /// A file is set up once: its layout is recorded, and an open of a file
    /// that has it still finds every table.
    #[test]
    fn the_index_database_is_set_up_once_and_says_so() {
        let first = open_index_db().unwrap();
        let layout: i64 = first.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
        assert_eq!(layout, INDEX_DB_LAYOUT);
        let again = open_index_db().unwrap();
        let tables: i64 = again
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('sources', 'tags', 'targets', 'links', 'tag_values', 'non_tags', 'legacy_imports')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(tables, 7);
        let foreign_keys: i64 = again.pragma_query_value(None, "foreign_keys", |row| row.get(0)).unwrap();
        assert_eq!(foreign_keys, 1, "per-connection settings still apply");
    }

    /// Tests keep their index rows out of the developer's real cache.
    #[test]
    fn tests_write_their_own_index_database() {
        let path = index_db_path();
        assert!(path.starts_with(std::env::temp_dir()), "{}", path.display());
        assert_ne!(path, baboon_cache_path("indexes.sqlite3"));
    }
    use std::path::MAIN_SEPARATOR;

    #[test]
    fn a_legacy_group_tag_too_wide_for_32_bits_is_refused_rather_than_truncated() {
        let item = |group_tag: u64| {
            serde_json::json!({ "key": "file:/k/a.bitmap", "display_path": "a.bitmap", "group_tag": group_tag })
        };
        assert_eq!(entry_from_index_item(&item(0x6269_746D)).map(|entry| entry.group_tag), Some(0x6269_746D));
        assert!(entry_from_index_item(&item(0x1_6269_746D)).is_none());
        let fingerprint = serde_json::json!({ "size": 1, "modified_secs": 2, "modified_nanos": 1u64 << 40 });
        assert!(fingerprint_from_index_item(&fingerprint).is_none());
    }

    use crate::core::test_kits::{compat_json as sample_json, compat_samples as samples};

    fn group(fourcc: [u8; 4]) -> u32 {
        u32::from_be_bytes(fourcc)
    }

    fn scratch(name: &str) -> PathBuf {
        crate::core::test_kits::unique_temp_dir(&format!("compat-{name}"))
    }

    /// A copy of a sample index database in `folder`, opened as the app opens
    /// its own: brought to the current layout.
    fn sample_index(folder: &Path, file: &str) -> Connection {
        let copy = folder.join(file);
        // Written, not copied: a copy takes a read-only checkout's permissions
        // along.
        fs::write(&copy, fs::read(samples().join("index").join(file)).expect("read the sample index")).unwrap();
        open_index_db_at(&copy).expect("open the sample index")
    }

    /// Every key kind in `tag_keys.json`, rebuilt by the function the loaders use.
    #[test]
    fn compat_entry_keys_are_spelled_as_saved() {
        let keys = sample_json("tag_keys.json");
        let key = |kind: &str| keys[kind].as_str().unwrap().to_owned();

        // Paths are written as displayed, whatever their shape, on every OS.
        for (kind, path) in [
            (
                "file_windows",
                r"C:\Program Files (x86)\Steam\steamapps\common\H3EK\tags\objects\weapons\rifle\assault_rifle\assault_rifle.weapon",
            ),
            (
                "file_unc",
                r"\\fileserver\share\H2EK\tags\objects\characters\masterchief\masterchief.biped",
            ),
            (
                "file_verbatim",
                r"\\?\C:\Kits\H3ODSTEK\tags\objects\vehicles\warthog\warthog.vehicle",
            ),
        ] {
            assert_eq!(file_entry_key(Path::new(path)), key(kind), "{kind}");
        }
        // Never split on `:`: the drive letter's colon is part of the path.
        assert!(key("file_windows").starts_with(r"file:C:\Program Files"));

        // A root joined with what the walk found: the separator added is the
        // platform's, so the saved spelling of the same tag differs by OS.
        let mixed = file_entry_key(
            &Path::new("C:/Kits/HREK/tags").join(r"objects\characters\elite\elite.biped"),
        );
        let posix = file_entry_key(
            &Path::new("/Users/me/Kits/H4EK/tags")
                .join("objects/weapons/rifle/storm_rifle/storm_rifle.weapon"),
        );
        #[cfg(windows)]
        {
            assert_eq!(mixed, key("file_mixed"));
            assert_eq!(
                posix,
                r"file:/Users/me/Kits/H4EK/tags\objects/weapons/rifle/storm_rifle/storm_rifle.weapon"
            );
        }
        #[cfg(not(windows))]
        {
            assert_eq!(
                mixed,
                r"file:C:/Kits/HREK/tags/objects\characters\elite\elite.biped"
            );
            assert_eq!(posix, key("file_posix"));
        }

        // The group with its trailing spaces trimmed, the name as the cache has it.
        assert_eq!(
            cache_entry_key(
                group(*b"bitm"),
                r"objects\weapons\rifle\assault_rifle\bitmaps\assault_rifle_diffuse"
            ),
            key("cache_bitm")
        );
        assert_eq!(
            cache_entry_key(group(*b"rm  "), r"shaders\default"),
            key("cache_rm")
        );
        assert_eq!(
            cache_entry_key(group(*b"snd!"), r"sound\weapons\assault_rifle\fire"),
            key("cache_snd")
        );

        // The container's file stem, then the payload path in its original case.
        for (kind, utoc, payload) in [
            (
                "ublock_base",
                "/Paks/pakchunk0-WinGDK.utoc",
                "Meteorite/Content/Tags/objects/characters/marine/marine-biped.ubulk",
            ),
            (
                "ublock_level",
                "/Paks/pakchunk240-WinGDK.utoc",
                "Meteorite/Content/Tags/levels/halo1/solo/a30/_Generated_/a30-scenario.ubulk",
            ),
            (
                "ublock_mod",
                "/Paks/~mods/mymod_P.utoc",
                "Meteorite/Content/Tags/objects/characters/marine/marine_copy-biped.ubulk",
            ),
        ] {
            let label = container_chunk_label(Path::new(utoc));
            assert_eq!(container_entry_key(&label, payload), key(kind), "{kind}");
        }
        assert_eq!(
            container_chunk_label(Path::new("/Paks/PakChunk7-WinGDK.UTOC")),
            "PakChunk7-WinGDK",
            "the stem keeps its case"
        );
        assert_eq!(
            container_chunk_label(Path::new("/Paks/~mods/my.mod_P.utoc")),
            "my.mod_P",
            "only the extension is dropped"
        );

        // A bare key from before `file:` existed names no location at all.
        assert!(!key("legacy_bare").contains(':'));
    }

    /// What a folder scan saves: `file:`, the root exactly as it was given, then
    /// the walked names joined with the platform's separator. Not canonicalized,
    /// so a root under a symlink (macOS's `/var`) keeps its spelling.
    #[test]
    fn compat_a_folder_scan_keys_tags_on_the_root_as_given() {
        let root = scratch("scan");
        let folder = root.join("objects").join("a");
        std::fs::create_dir_all(&folder).unwrap();
        let mut header = [0u8; 64];
        header[48..52].copy_from_slice(b"weap");
        header[60..64].copy_from_slice(b"BLAM");
        std::fs::write(folder.join("b.weapon"), header).unwrap();

        let scan = |root: &Path| {
            let entries = scan_folder_subtree_entries(root, Path::new(""), &TagNameIndex::default())
                .expect("scan");
            assert_eq!(entries.len(), 1);
            entries[0].key.clone()
        };
        let s = MAIN_SEPARATOR;
        assert_eq!(
            scan(&root),
            format!("file:{}{s}objects{s}a{s}b.weapon", root.display())
        );
        // macOS's temp dir is under `/var`, a symlink, unless TMPDIR points
        // somewhere else; where the two spellings differ, the key keeps the one
        // it was given.
        let canonical = std::fs::canonicalize(&root).unwrap();
        if canonical != root {
            assert!(
                !scan(&root).starts_with(&format!("file:{}", canonical.display())),
                "the root is reached through a symlink; the key must not resolve it"
            );
        }
        // A root typed with forward slashes on Windows keeps them; what the walk
        // adds uses backslashes. Both halves are saved as they are.
        #[cfg(windows)]
        {
            let typed = root.display().to_string().replace('\\', "/");
            assert_eq!(
                scan(Path::new(&typed)),
                format!(r"file:{typed}\objects\a\b.weapon")
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The index database finds a source by `(game, cache_root_key(root))`. The
    /// key is the root as given (canonical when it exists); on Windows it is also
    /// lowered and given backslashes, so any spelling of the same folder matches.
    #[test]
    fn compat_cache_root_keys() {
        let existing = scratch("root-key");
        let canonical = std::fs::canonicalize(&existing).unwrap();
        #[cfg(not(windows))]
        {
            for missing in [
                "/nonexistent-baboon-compat/Kits/H4EK/tags",
                "C:/Kits/HREK/tags",
                r"C:\Kits\HREK\Tags",
            ] {
                assert_eq!(cache_root_key(Path::new(missing)), missing, "kept as given");
            }
            assert_eq!(
                cache_root_key(&existing),
                canonical.display().to_string(),
                "an existing root is canonicalized"
            );
            // Through a symlink (macOS's `/var`, unless TMPDIR says otherwise)
            // the canonical spelling differs from the one given.
            if canonical != existing {
                assert_ne!(cache_root_key(&existing), existing.display().to_string());
            }
        }
        #[cfg(windows)]
        {
            assert_eq!(
                cache_root_key(Path::new("Q:/Nonexistent-Baboon-Compat/HREK/Tags")),
                r"q:\nonexistent-baboon-compat\hrek\tags"
            );
            assert_eq!(
                cache_root_key(Path::new(r"\\?\Q:\Nonexistent-Baboon-Compat\Tags")),
                r"\\?\q:\nonexistent-baboon-compat\tags"
            );
            let key = cache_root_key(&existing);
            assert!(key.starts_with(r"\\?\"), "{key}");
            assert_eq!(key, canonical.display().to_string().to_ascii_lowercase());
            let shouted = existing.display().to_string().to_ascii_uppercase();
            assert_eq!(cache_root_key(Path::new(&shouted)), key, "case does not matter");
        }
        let _ = std::fs::remove_dir_all(&existing);
    }

    /// A version 1 index is not read at all: its display paths are spelled with
    /// `/`, and the scan it falls back to writes version 2 in its place.
    #[test]
    fn compat_index_database_v1_is_not_read() {
        let folder = scratch("index-v1");
        let conn = sample_index(&folder, "indexes.sqlite3");
        for (game, root) in [
            ("halo4_mcc", "/Users/me/Kits/H4EK/tags"),
            ("haloreach_mcc", "C:/Kits/HREK/tags"),
            ("haloreach_mcc", r"C:\KITS\hrek\TAGS"),
        ] {
            assert!(load_entry_index_from_conn(&conn, game, Path::new(root), true).is_none(), "{game}");
        }
        drop(conn);
        let _ = fs::remove_dir_all(&folder);
    }

    /// The sample database through the real row decoder. A row whose key names
    /// no file (a bare key from before `file:`) is skipped, not fatal.
    #[test]
    fn compat_index_database_rows() {
        let folder = scratch("index-v2");
        let conn = sample_index(&folder, "indexes.v2.sqlite3");
        let display = load_entry_index_from_conn(&conn, "halo4_mcc", Path::new("/Users/me/Kits/H4EK/tags"), false)
            .and_then(|(entries, _)| entries.into_iter().next())
            .map(|entry| entry.display_path);
        #[cfg(not(windows))]
        assert_eq!(
            display.as_deref(),
            Some(r"objects\weapons\rifle\storm_rifle\storm_rifle.weapon"),
            "display paths are tag paths"
        );
        #[cfg(windows)]
        let _ = display;
        let keys = |game: &str, root: &str| {
            let refresh = load_entry_index_from_conn(&conn, game, Path::new(root), true);
            let catalogue = load_entry_index_from_conn(&conn, game, Path::new(root), false);
            assert_eq!(refresh.is_some(), catalogue.is_some());
            refresh.zip(catalogue).map(|((entries, fingerprints), (catalogue, discarded))| {
                assert!(discarded.is_empty(), "the catalogue must not populate the refresh map");
                assert!(entries.iter().map(|entry| &entry.key).eq(catalogue.iter().map(|entry| &entry.key)));
                (
                    entries.into_iter().map(|entry| entry.key).collect::<Vec<_>>(),
                    fingerprints.len(),
                )
            })
        };
        let keys_file = sample_json("tag_keys.json");
        let key = |kind: &str| keys_file[kind].as_str().unwrap().to_owned();

        // Saved on a Unix host: the root key is the path, case and all.
        let h4 = keys("halo4_mcc", "/Users/me/Kits/H4EK/tags");
        // Saved on Windows for a root that did not canonicalize.
        let hr = keys("haloreach_mcc", "C:/Kits/HREK/tags");
        let hr_shouted = keys("haloreach_mcc", r"C:\KITS\hrek\TAGS");
        #[cfg(not(windows))]
        {
            assert_eq!(h4, Some((vec![key("file_posix")], 1)), "bare key skipped");
            assert_eq!(hr, None, "a Windows root key is not this host's spelling");
            assert_eq!(hr_shouted, None);
            assert_eq!(keys("halo4_mcc", "/users/me/kits/h4ek/tags"), None, "case matters here");
        }
        #[cfg(windows)]
        {
            assert_eq!(h4, None, "a Unix root key is not this host's spelling");
            assert_eq!(hr, Some((vec![key("file_mixed")], 1)));
            assert_eq!(hr_shouted, hr, "any case of the same root");
        }
        assert_eq!(keys("halo3_mcc", "/nowhere"), None);
        drop(conn);
        let _ = fs::remove_dir_all(&folder);
    }

    /// The references of an index of the older layout are all there in the
    /// new one, each target once whatever case it was spelled in, and the old
    /// tables are gone. A second open changes nothing.
    #[test]
    fn compat_index_database_references_move_to_the_new_layout() {
        let folder = scratch("index-references");
        let old = Connection::open(folder.join("indexes.v2.sqlite3")).unwrap();
        old.execute_batch(
            r"CREATE TABLE sources (id INTEGER PRIMARY KEY, game TEXT NOT NULL, root_key TEXT NOT NULL,
                schema_version INTEGER NOT NULL DEFAULT 1, updated_at INTEGER NOT NULL DEFAULT 0, UNIQUE(game, root_key));
              CREATE TABLE entries (source_id INTEGER NOT NULL, key TEXT NOT NULL, rel_path TEXT NOT NULL,
                display_path TEXT NOT NULL, group_tag INTEGER NOT NULL, group_name TEXT, size INTEGER,
                modified_secs INTEGER, modified_nanos INTEGER, PRIMARY KEY(source_id, key));
              CREATE TABLE dependencies (source_id INTEGER NOT NULL, tag_key TEXT NOT NULL,
                dep_group_tag INTEGER NOT NULL, dep_rel_path TEXT NOT NULL,
                PRIMARY KEY(source_id, tag_key, dep_group_tag, dep_rel_path));
              CREATE TABLE indexed_tags (source_id INTEGER NOT NULL, tag_key TEXT NOT NULL, PRIMARY KEY(source_id, tag_key));
              INSERT INTO sources VALUES (1, 'halo3_mcc', 'here', 2, 5), (2, 'halo3_mcc', 'older', 1, 5);
              INSERT INTO entries VALUES
                (1, 'file:/b', 'b', 'b', 7, 'biped', 10, 20, 30),
                (1, 'file:/a', 'a', 'a', 7, NULL, 11, 21, 31),
                (2, 'file:/c', 'c', 'c', 7, NULL, 12, 22, 32);
              INSERT INTO indexed_tags VALUES (1, 'file:/a'), (1, 'file:/b'), (1, 'file:/gone');
              INSERT INTO dependencies VALUES
                (1, 'file:/a', 9, 'objects\tex'), (1, 'file:/b', 9, 'Objects\Tex'), (1, 'file:/b', 9, 'objects\other'),
                (1, 'file:/gone', 9, 'objects\tex');
              PRAGMA user_version = 2;",
        )
        .unwrap();
        drop(old);

        for _ in 0..2 {
            let conn = open_index_db_at(&folder.join("indexes.v2.sqlite3")).unwrap();
            assert_eq!(index_db_layout(&conn).unwrap(), INDEX_DB_LAYOUT);
            let list = |sql: &str| {
                conn.prepare(sql)
                    .unwrap()
                    .query_map([], |row| row.get(0))
                    .unwrap()
                    .collect::<rusqlite::Result<Vec<String>>>()
                    .unwrap()
            };
            assert_eq!(
                list("SELECT tag_id || ' ' || key || ' ' || listed || links_known FROM tags ORDER BY tag_id"),
                ["1 file:/a 11", "2 file:/b 11", "3 file:/gone 01"]
            );
            assert_eq!(
                list(
                    "SELECT t.key || ' ' || g.group_tag || ' ' || lower(g.name)
                     FROM links l
                     JOIN tags t ON t.source_id = l.source_id AND t.tag_id = l.from_id
                     JOIN targets g ON g.source_id = l.source_id AND g.to_id = l.to_id
                     ORDER BY 1"
                ),
                [r"file:/a 9 objects\tex", r"file:/b 9 objects\other", r"file:/b 9 objects\tex", r"file:/gone 9 objects\tex"]
            );
            assert_eq!(list("SELECT CAST(COUNT(*) AS TEXT) FROM targets"), ["2"]);
            assert!(
                list("SELECT name FROM sqlite_master WHERE name IN ('entries', 'dependencies', 'indexed_tags')").is_empty()
            );
        }
        let _ = fs::remove_dir_all(&folder);
    }

    /// The JSON indexes Genesis and early Baboon wrote, still read for migration.
    #[test]
    fn compat_legacy_json_index() {
        let h3_root = Path::new(
            r"C:\Program Files (x86)\Steam\steamapps\common\H3EK\tags",
        );
        let (entries, fingerprints) =
            parse_entry_index(h3_root, &sample_json("legacy_index/halo3_mcc_index.json"))
                .expect("halo3 index");
        assert_eq!(entries.len(), 2);
        // Listed in path order, as the browser lists them, not file order.
        let paths: Vec<_> = entries.iter().map(|entry| entry.display_path.as_str()).collect();
        assert_eq!(
            paths,
            [
                r"objects\characters\masterchief\masterchief.model",
                r"objects\weapons\rifle\assault_rifle\assault_rifle.weapon",
            ]
        );
        assert_eq!(
            entries[1].key,
            sample_json("tag_keys.json")["file_windows"].as_str().unwrap()
        );
        assert_eq!(fingerprints.len(), 1, "only the item with size and time");
        assert!(
            parse_entry_index(
                Path::new("/somewhere/else"),
                &sample_json("legacy_index/halo3_mcc_index.json")
            )
            .is_none(),
            "an index saved for another root is not this one's"
        );
        // An item without `file:` is skipped, not the whole legacy index: its
        // file is still on disk, so the next refresh finds it again.
        let reach_root = Path::new("C:/Kits/HREK/tags");
        let (entries, _) =
            parse_entry_index(reach_root, &sample_json("legacy_index/haloreach_mcc_index.json"))
                .expect("reach index");
        let paths: Vec<_> = entries.iter().map(|entry| entry.display_path.as_str()).collect();
        assert_eq!(paths, [r"objects\characters\elite\elite.biped"]);
    }
    /// A saved entry whose folder is spelled in another case than on disk
    /// (as an earlier move can leave) comes back spelled as the disk has it,
    /// not as saved. Reused as saved, it kept the old spelling for good and
    /// every move's check against the disk disagreed.
    #[test]
    fn a_saved_entry_spelled_differently_from_the_disk_is_corrected() {
        let definitions = crate::core::bundled::locate_definitions_root();
        let names = crate::core::format::TagNameIndex::load_game(
            &definitions,
            crate::core::game::GameId::Halo3,
        )
        .unwrap();
        let root = scratch("case-heal");
        let path = root.join("objects").join("crate.render_model");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        blam_tags::TagFile::new(definitions.join("halo3_mcc").join("render_model.json"))
            .unwrap()
            .write(&path)
            .unwrap();
        let mut saved = loose_file_entry(&root, &path, &names)
            .unwrap()
            .expect("a tag");
        let right = saved.key.clone();
        let shouted = root.join("OBJECTS").join("crate.render_model");
        saved.key = file_entry_key(&shouted);
        let wrong = saved.key.clone();
        saved.location = TagEntryLocation::LooseFile(shouted);
        let fingerprints = HashMap::from([(
            normalize_rel_path(Path::new("objects/crate.render_model")),
            file_fingerprint(&path).unwrap().unwrap(),
        )]);
        let refreshed = refresh_entry_index_from_cache_with_progress(
            &root,
            &names,
            &[saved],
            &fingerprints,
            &|_| Ok(()),
        )
        .unwrap();
        assert_eq!(
            refreshed
                .entries
                .iter()
                .map(|entry| entry.key.clone())
                .collect::<Vec<_>>(),
            std::slice::from_ref(&right)
        );
        assert_eq!(
            refreshed
                .touched_entries()
                .map(|entry| entry.key.clone())
                .collect::<Vec<_>>(),
            [right]
        );
        assert_eq!(
            refreshed.removed_keys,
            [wrong],
            "the old spelling's row and references are dropped"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An unchanged file's entry takes its group name and display path from
    /// the names the refresh runs with, not the ones it was saved under, so a
    /// name saved wrong (a cross-game fallback) does not stay for good.
    #[test]
    fn an_unchanged_tag_takes_its_names_from_the_current_definitions() {
        let definitions = crate::core::bundled::locate_definitions_root();
        let names = crate::core::format::TagNameIndex::load_game(
            &definitions,
            crate::core::game::GameId::Halo3,
        )
        .unwrap();
        let root = scratch("stale-names");
        let path = root.join("objects").join("crate.render_model");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        blam_tags::TagFile::new(definitions.join("halo3_mcc").join("render_model.json"))
            .unwrap()
            .write(&path)
            .unwrap();
        let fresh = loose_file_entry(&root, &path, &names).unwrap().expect("a tag");
        let mut saved = fresh.clone();
        saved.group_name = Some("not_a_group".into());
        saved.display_path = r"objects\crate.mode".to_owned();
        let fingerprints = HashMap::from([(
            normalize_rel_path(Path::new("objects/crate.render_model")),
            file_fingerprint(&path).unwrap().unwrap(),
        )]);
        let refreshed =
            refresh_entry_index_from_cache_with_progress(&root, &names, &[saved], &fingerprints, &|_| Ok(()))
                .unwrap();
        assert_eq!(refreshed.updated, 0, "reused, not read again");
        assert!(refreshed.changed, "the corrected names are saved");
        assert_eq!(refreshed.entries[0].group_name, fresh.group_name);
        assert_eq!(refreshed.entries[0].display_path, fresh.display_path);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A saved key spelled with other separators than the file's key now (a
    /// root typed `C:/Kits/tags` against `C:\Kits\tags`, which share a
    /// saved index on Windows) is re-keyed like a letter-case difference,
    /// not reused beside the key the browser builds.
    #[test]
    fn a_saved_key_with_other_separators_is_re_keyed_not_reused() {
        let definitions = crate::core::bundled::locate_definitions_root();
        let names = crate::core::format::TagNameIndex::load_game(
            &definitions,
            crate::core::game::GameId::Halo3,
        )
        .unwrap();
        let root = scratch("separator-heal");
        let path = root.join("objects").join("crate.render_model");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        blam_tags::TagFile::new(definitions.join("halo3_mcc").join("render_model.json"))
            .unwrap()
            .write(&path)
            .unwrap();
        let mut saved = loose_file_entry(&root, &path, &names).unwrap().expect("a tag");
        let right = saved.key.clone();
        let other = if right.contains('/') { right.replace('/', "\\") } else { right.replace('\\', "/") };
        saved.key = other.clone();
        let fingerprints = HashMap::from([(
            normalize_rel_path(Path::new("objects/crate.render_model")),
            file_fingerprint(&path).unwrap().unwrap(),
        )]);
        let refreshed =
            refresh_entry_index_from_cache_with_progress(&root, &names, &[saved], &fingerprints, &|_| Ok(()))
                .unwrap();
        let keys: Vec<_> = refreshed.entries.iter().map(|entry| entry.key.clone()).collect();
        assert_eq!(keys, [right]);
        assert_eq!(refreshed.removed_keys, [other]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// On a case-sensitive file system two tags whose paths differ only in
    /// letter case are two tags: a refresh keeps both rows, rather than one
    /// displacing the other and its row being deleted every refresh.
    #[test]
    fn tags_differing_only_in_case_on_a_case_sensitive_disk_both_stay() {
        let definitions = crate::core::bundled::locate_definitions_root();
        let names = crate::core::format::TagNameIndex::load_game(
            &definitions,
            crate::core::game::GameId::Halo3,
        )
        .unwrap();
        let root = scratch("case-siblings");
        let lower = root.join("objects").join("crate.render_model");
        let upper = root.join("objects").join("CRATE.render_model");
        std::fs::create_dir_all(lower.parent().unwrap()).unwrap();
        let write = |path: &Path| {
            blam_tags::TagFile::new(definitions.join("halo3_mcc").join("render_model.json"))
                .unwrap()
                .write(path)
                .unwrap();
        };
        write(&lower);
        if upper.exists() {
            eprintln!("skipped: this file system ignores letter case");
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        write(&upper);
        let cached: Vec<TagEntry> = [&lower, &upper]
            .into_iter()
            .map(|path| loose_file_entry(&root, path, &names).unwrap().expect("a tag"))
            .collect();
        let refreshed = refresh_entry_index_from_cache_with_progress(
            &root,
            &names,
            &cached,
            &HashMap::new(),
            &|_| Ok(()),
        )
        .unwrap();
        let mut keys: Vec<_> = refreshed.entries.iter().map(|entry| entry.key.clone()).collect();
        keys.sort_unstable();
        let mut expected: Vec<_> = cached.iter().map(|entry| entry.key.clone()).collect();
        expected.sort_unstable();
        assert_eq!(keys, expected);
        assert!(refreshed.removed_keys.is_empty(), "{:?}", refreshed.removed_keys);
        assert_eq!(refreshed.added, 0, "both were known");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn halo3_names() -> crate::core::format::TagNameIndex {
        crate::core::format::TagNameIndex::load_game(
            &crate::core::bundled::locate_definitions_root(),
            crate::core::game::GameId::Halo3,
        )
        .unwrap()
    }

    fn write_render_model(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        blam_tags::TagFile::new(
            crate::core::bundled::locate_definitions_root()
                .join("halo3_mcc")
                .join("render_model.json"),
        )
        .unwrap()
        .write(path)
        .unwrap();
    }

    #[test]
    fn a_short_header_does_not_evict_a_known_tag() {
        let names = halo3_names();
        let root = scratch("entry-refresh-short-header");
        let path = root.join("objects").join("crate.render_model");
        write_render_model(&path);
        let entry = loose_file_entry(&root, &path, &names).unwrap().expect("a tag");
        let fingerprints = HashMap::from([(
            normalize_rel_path(path.strip_prefix(&root).unwrap()),
            file_fingerprint(&path).unwrap().unwrap(),
        )]);
        let refresh = || {
            refresh_entry_index_remembering_non_tags(
                &root,
                &names,
                std::slice::from_ref(&entry),
                &fingerprints,
                &HashMap::new(),
                &|_| Ok(()),
            )
            .unwrap()
        };

        std::fs::write(&path, b"partial header").unwrap();
        let (partial, non_tags) = refresh();
        assert_eq!(partial.entries.len(), 1);
        assert_eq!(partial.entries[0].key, entry.key);
        assert!(partial.removed_keys.is_empty());
        assert!(non_tags.is_empty());

        std::fs::write(&path, [b'x'; 64]).unwrap();
        let (not_a_tag, _) = refresh();
        assert!(not_a_tag.entries.is_empty());
        assert_eq!(not_a_tag.removed_keys, std::slice::from_ref(&entry.key));

        std::fs::remove_file(&path).unwrap();
        let (deleted, _) = refresh();
        assert!(deleted.entries.is_empty());
        assert_eq!(deleted.removed_keys, std::slice::from_ref(&entry.key));
        let _ = std::fs::remove_dir_all(root);
    }

    /// The database hands rows back in NOCASE order, which puts
    /// `objects\a.render_model` and `objects\a\b.render_model` the other way
    /// round from `natural_key`. Compared by position, an unchanged kit was
    /// reported changed on every refresh.
    #[test]
    fn an_unchanged_kit_in_another_order_is_not_changed() {
        let names = halo3_names();
        let root = scratch("order-unchanged");
        let first = root.join("objects").join("a.render_model");
        let second = root.join("objects").join("a").join("b.render_model");
        write_render_model(&first);
        write_render_model(&second);
        let mut cached: Vec<TagEntry> = [&first, &second]
            .into_iter()
            .map(|path| loose_file_entry(&root, path, &names).unwrap().expect("a tag"))
            .collect();
        let fingerprints: HashMap<String, EntryFingerprint> = [&first, &second]
            .into_iter()
            .map(|path| {
                (
                    normalize_rel_path(path.strip_prefix(&root).unwrap()),
                    file_fingerprint(path).unwrap().unwrap(),
                )
            })
            .collect();
        for _ in 0..2 {
            let refreshed = refresh_entry_index_from_cache_with_progress(
                &root,
                &names,
                &cached,
                &fingerprints,
                &|_| Ok(()),
            )
            .unwrap();
            assert!(!refreshed.changed, "the same files in another order");
            cached.reverse();
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A file a refresh found is not a tag is remembered with its
    /// fingerprint, and while that is unchanged the next refresh does not
    /// open it again; a changed one is probed as before.
    #[test]
    fn an_unchanged_non_tag_is_not_opened_again_by_the_next_refresh() {
        let names = halo3_names();
        let root = scratch("non-tags-remembered");
        let readme = root.join("readme.txt");
        std::fs::write(&readme, vec![b'x'; 128]).unwrap();
        let model = root.join("objects").join("a.render_model");
        write_render_model(&model);
        let rel = |path: &Path| path_to_display(path.strip_prefix(&root).unwrap());

        let (first, non_tags) =
            refresh_entry_index_remembering_non_tags(&root, &names, &[], &HashMap::new(), &HashMap::new(), &|_| Ok(()))
                .unwrap();
        assert_eq!(first.entries.len(), 1, "the render model is a tag");
        assert_eq!(non_tags.get(&rel(&readme)), file_fingerprint(&readme).unwrap().as_ref());
        assert!(!non_tags.contains_key(&rel(&model)), "a tag is not remembered as a non-tag");

        // Told the tag file was a non-tag at its current fingerprint, the
        // refresh takes that over the file: proof it did not open it.
        let mut remembered = non_tags.clone();
        remembered.insert(rel(&model), file_fingerprint(&model).unwrap().unwrap());
        let (skipped, _) =
            refresh_entry_index_remembering_non_tags(&root, &names, &[], &HashMap::new(), &remembered, &|_| Ok(()))
                .unwrap();
        assert!(skipped.entries.is_empty(), "an unchanged remembered file is not probed");

        // A remembered fingerprint that no longer matches is probed again.
        let mut stale = non_tags;
        stale.insert(
            rel(&model),
            EntryFingerprint { size: 1, modified_secs: 0, modified_nanos: 0 },
        );
        let (probed, _) =
            refresh_entry_index_remembering_non_tags(&root, &names, &[], &HashMap::new(), &stale, &|_| Ok(()))
                .unwrap();
        assert_eq!(probed.entries.len(), 1, "a changed file is probed again");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The non-tags a refresh found are saved for the folder's index and read
    /// back, and replaced as a set by the next save.
    #[test]
    fn remembered_non_tags_round_trip_through_the_index() {
        let root = scratch("non-tags-saved");
        let game = "non_tag_round_trip_test";
        save_entry_index(game, &root, &[]).unwrap();
        let mut non_tags = HashMap::new();
        non_tags.insert(
            r"docs\readme.txt".to_owned(),
            EntryFingerprint { size: 12, modified_secs: 34, modified_nanos: 56 },
        );
        save_non_tags(game, &root, &non_tags).unwrap();
        assert_eq!(load_non_tags(game, &root), non_tags);
        save_non_tags(game, &root, &HashMap::new()).unwrap();
        assert!(load_non_tags(game, &root).is_empty(), "a later save replaces the set");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A cached entry saved under another spelling of the root is dropped
    /// with its row, rather than kept beside the entry probed under this one.
    #[test]
    fn a_cached_entry_under_another_root_spelling_is_removed() {
        let names = halo3_names();
        let root = scratch("root-spelling");
        let path = root.join("objects").join("crate.render_model");
        write_render_model(&path);
        let elsewhere = root.with_file_name(format!(
            "{}-alias",
            root.file_name().unwrap().to_string_lossy()
        ));
        let mut stale = loose_file_entry(&root, &path, &names).unwrap().expect("a tag");
        let aliased = elsewhere.join("objects").join("crate.render_model");
        stale.key = file_entry_key(&aliased);
        stale.location = TagEntryLocation::LooseFile(aliased);
        let stale_key = stale.key.clone();
        let refreshed = refresh_entry_index_from_cache_with_progress(
            &root,
            &names,
            &[stale],
            &HashMap::new(),
            &|_| Ok(()),
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(refreshed.entries.len(), 1);
        assert!(refreshed.removed_keys.contains(&stale_key), "{:?}", refreshed.removed_keys);
    }

    /// A kit tool saving the tag between the read and the write must leave
    /// the row's fingerprint older than the file, so the next refresh reads it
    /// again, rather than the new fingerprint over the old references.
    #[test]
    fn a_row_keeps_the_fingerprint_taken_before_its_references_were_read() {
        let names = halo3_names();
        let root = scratch("read-stamp");
        let path = root.join("objects").join("crate.render_model");
        write_render_model(&path);
        let entry = loose_file_entry(&root, &path, &names).unwrap().expect("a tag");
        let game = "test-read-stamp";
        save_entry_index(game, &root, std::slice::from_ref(&entry)).unwrap();

        let stamp = ReadStamp::take(&entry);
        let before = file_fingerprint(&path).unwrap().unwrap();
        // The tool's save lands after the references were read.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.extend_from_slice(&[0; 16]);
        std::fs::write(&path, bytes).unwrap();
        let mut writer = EntryIndexWriter::open(game, &root).unwrap().expect("an index");
        writer.upsert_with_row(&root, &entry, Some(&KitTagRow::default()), stamp).unwrap();
        drop(writer);

        let (_, fingerprints) = load_entry_index_from_db(game, &root, true).unwrap();
        remove_test_index_rows(game);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(
            fingerprints.get(&normalize_rel_path(Path::new("objects/crate.render_model"))),
            Some(&before)
        );
    }

    /// Queued row writes run in the order they were sent, and a reader of
    /// the index waits for them: a delete then an upsert of the same tag
    /// leaves its row, the reverse removes it.
    #[test]
    fn queued_index_row_writes_land_in_order_before_a_flush_returns() {
        let names = halo3_names();
        let root = scratch("queued-row-writes");
        let entry = |rel: &str| {
            let path = root.join(rel);
            write_render_model(&path);
            loose_file_entry(&root, &path, &names).unwrap().expect("a tag")
        };
        let (first, second) = (entry("objects/first.render_model"), entry("objects/second.render_model"));
        // Any game: the rows are keyed by this test's own temporary root too.
        let game_id = crate::core::game::GameId::Halo5;
        let game = game_id.as_str();
        save_entry_index(game, &root, std::slice::from_ref(&first)).unwrap();
        let upsert = |entry: &TagEntry| IndexRowWrite::Upsert {
            game: game_id, root: root.clone(), entry: Box::new(entry.clone()), row: None,
        };
        let delete = |entry: &TagEntry| IndexRowWrite::Delete { game: game_id, root: root.clone(), key: entry.key.clone() };
        let notices = super::super::SourceNotices::default();
        let keys = || {
            let mut keys: Vec<_> = load_entry_index(game, &root).unwrap_or_default().into_iter().map(|entry| entry.key).collect();
            keys.sort();
            keys
        };

        queue_index_row_write(delete(&first), &notices);
        queue_index_row_write(upsert(&second), &notices);
        queue_index_row_write(upsert(&first), &notices);
        let mut both = vec![first.key.clone(), second.key.clone()];
        both.sort();
        let after_upserts = keys();

        queue_index_row_write(upsert(&first), &notices);
        queue_index_row_write(delete(&first), &notices);
        let after_delete = keys();

        remove_test_index_rows(game);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(after_upserts, both, "the upsert after the delete wins");
        assert_eq!(after_delete, vec![second.key], "the delete after the upsert wins");
        assert!(notices.take().is_empty(), "writes that land report nothing");
    }

    #[test]
    fn entry_index_refresh_reuses_unchanged_metadata() {
        let root = temp_dir("index_refresh_unchanged");
        let game = unique_game("index_refresh_unchanged");
        fs::create_dir_all(root.join("objects")).unwrap();
        write_fake_tag(&root.join("objects/a.model"), *b"hlmt");
        write_fake_tag(&root.join("objects/b.shader"), *b"shdr");
        let names = TagNameIndex::default();
        let entries = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&game, &root, &entries).unwrap();

        let refresh = refresh_entry_index(&game, &root, &names).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert!(!refresh.changed);
        assert_eq!(refresh.added, 0);
        assert_eq!(refresh.updated, 0);
        assert_eq!(refresh.removed, 0);
        assert_eq!(refresh.entries.len(), 2);
    }

    /// The refresh fans its per-file work out across every core, so its result
    /// must not depend on how the files happened to be split between workers.
    ///
    /// Run with one worker and with seven, so the comparison holds on any
    /// machine (chunking follows the worker count, not the file count: a
    /// one-core runner made one chunk however many files there were), over a
    /// mix of tags, non-tags, and a changed file, so the merged counts and the
    /// final ordering are exercised rather than a single worker's happy path.
    #[test]
    fn entry_index_refresh_is_the_same_however_it_is_split_across_workers() {
        for workers in [1, 7] {
            crate::core::source::ENTRY_REFRESH_WORKERS.with(|count| count.set(Some(workers)));
            entry_index_refresh_split_across_workers(workers);
        }
        crate::core::source::ENTRY_REFRESH_WORKERS.with(|count| count.set(None));
    }

    fn entry_index_refresh_split_across_workers(workers: usize) {
        let root = temp_dir(&format!("index_refresh_parallel_{workers}"));
        let game = unique_game(&format!("index_refresh_parallel_{workers}"));
        fs::create_dir_all(root.join("objects")).unwrap();
        for i in 0..400 {
            write_fake_tag(&root.join(format!("objects/tag{i:03}.model")), *b"hlmt");
        }
        // Not tags: they must be walked, counted as seen, and left out.
        for i in 0..40 {
            fs::write(root.join(format!("objects/note{i:02}.txt")), b"not a tag").unwrap();
        }
        let names = TagNameIndex::default();
        let entries = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&game, &root, &entries).unwrap();

        let unchanged = refresh_entry_index(&game, &root, &names).unwrap();
        assert!(!unchanged.changed, "nothing on disk moved");
        assert_eq!(unchanged.added, 0);
        assert_eq!(unchanged.updated, 0);
        assert_eq!(unchanged.removed, 0);
        assert_eq!(unchanged.entries.len(), 400);
        // Sorted, and sorted the same way a full scan sorts — the browser draws
        // folders in entry-vector order.
        assert_eq!(
            unchanged
                .entries
                .iter()
                .map(|entry| entry.display_path.clone())
                .collect::<Vec<_>>(),
            entries
                .iter()
                .map(|entry| entry.display_path.clone())
                .collect::<Vec<_>>()
        );

        // One file changes and one appears; the counts have to survive being
        // tallied by whichever worker happened to see them.
        write_fake_tag(&root.join("objects/tag007.model"), *b"bipd");
        write_fake_tag(&root.join("objects/brand_new.weapon"), *b"weap");
        let changed = refresh_entry_index(&game, &root, &names).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert!(changed.changed);
        assert_eq!(changed.added, 1, "one file appeared");
        assert_eq!(changed.updated, 1, "one file's group changed");
        assert_eq!(changed.removed, 0);
        assert_eq!(changed.entries.len(), 401);
    }

    #[test]
    fn entry_index_refresh_reprobes_changed_files_and_drops_deleted_files() {
        let root = temp_dir("index_refresh_changed");
        let game = unique_game("index_refresh_changed");
        fs::create_dir_all(root.join("objects")).unwrap();
        let changed = root.join("objects/a.model");
        let removed = root.join("objects/b.shader");
        let added = root.join("objects/c.biped");
        write_fake_tag(&changed, *b"hlmt");
        write_fake_tag(&removed, *b"shdr");
        let names = TagNameIndex::default();
        let entries = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&game, &root, &entries).unwrap();

        write_fake_tag_with_padding(&changed, *b"bipd", 1);
        fs::remove_file(&removed).unwrap();
        write_fake_tag(&added, *b"bipd");
        let refresh = refresh_entry_index(&game, &root, &names).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert!(refresh.changed);
        assert_eq!(refresh.added, 1);
        assert_eq!(refresh.updated, 1);
        assert_eq!(refresh.removed, 1);
        let paths = refresh
            .entries
            .iter()
            .map(|entry| entry.display_path.as_str())
            .collect::<Vec<_>>();
        assert_eq!(paths, vec!["objects\\a.biped", "objects\\c.biped"]);
    }

    /// A save's temp file holds a whole tag, and one a forced exit left behind
    /// stays. It is never listed, and an index that already lists one drops it.
    #[test]
    fn a_save_in_progress_is_not_listed_and_leaves_an_index_that_has_it() {
        let root = temp_dir("index_refresh_temp_file");
        let game = unique_game("index_refresh_temp_file");
        fs::create_dir_all(root.join("objects")).unwrap();
        let leftover = root.join("objects/.a.biped.blam-save-123-4.tmp");
        write_fake_tag(&root.join("objects/a.biped"), *b"bipd");
        write_fake_tag(&leftover, *b"bipd");
        let names = TagNameIndex::default();
        let scanned = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        let mut listed = scanned.clone();
        listed.push(loose_file_entry(&root, &leftover, &names).unwrap().expect("it reads as a tag"));
        save_entry_index(&game, &root, &listed).unwrap();
        let refresh = refresh_entry_index(&game, &root, &names).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        let paths = |entries: &[TagEntry]| entries.iter().map(|entry| entry.display_path.clone()).collect::<Vec<_>>();
        assert_eq!(paths(&scanned), ["objects\\a.biped"]);
        assert_eq!(paths(&refresh.entries), ["objects\\a.biped"]);
        assert_eq!(refresh.removed, 1);
    }

    #[test]
    fn load_entry_index_accepts_legacy_cache_without_metadata() {
        let root = temp_dir("legacy_index");
        let game = unique_game("legacy_index");
        fs::create_dir_all(root.join("objects")).unwrap();
        let path = root.join("objects/a.model");
        write_fake_tag(&path, *b"hlmt");
        let text = serde_json::to_string(&serde_json::json!({
            "root": root.display().to_string(),
            "entries": [{
                "key": file_entry_key(&path),
                "display_path": "objects/a.model",
                "group_tag": u32::from_be_bytes(*b"hlmt"),
                "group_name": null
            }]
        }))
        .unwrap();
        if let Some(parent) = index_path(&game).parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(index_path(&game), text).unwrap();

        let entries = load_entry_index(&game, &root).unwrap();
        let refresh = refresh_entry_index(&game, &root, &TagNameIndex::default()).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(entries.len(), 1);
        // The JSON held no fingerprint, so the migrated row has none either
        // and the refresh reads the file once rather than trusting the JSON.
        assert!(refresh.changed);
        assert_eq!(refresh.updated, 1);
        assert_eq!(refresh.entries.len(), 1);
    }

    /// A legacy JSON index is imported once. When the root's rows later go
    /// (a schema version raise drops them from view), the JSON, of whatever
    /// age, is not read back in as the current index.
    #[test]
    fn a_legacy_index_is_imported_once() {
        let root = temp_dir("legacy_index_once");
        let game = unique_game("legacy_index_once");
        fs::create_dir_all(root.join("objects")).unwrap();
        let path = root.join("objects/a.model");
        write_fake_tag(&path, *b"hlmt");
        let text = serde_json::to_string(&serde_json::json!({
            "root": root.display().to_string(),
            "entries": [{
                "key": file_entry_key(&path),
                "display_path": "objects/a.model",
                "group_tag": u32::from_be_bytes(*b"hlmt"),
                "group_name": null
            }]
        }))
        .unwrap();
        if let Some(parent) = index_path(&game).parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(index_path(&game), text).unwrap();

        let first = load_entry_index(&game, &root);
        let conn = open_index_db().unwrap();
        conn.execute("DELETE FROM sources WHERE game = ?1", params![game]).unwrap();
        let again = load_entry_index(&game, &root);

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(first.map(|entries| entries.len()), Some(1));
        assert!(again.is_none(), "the JSON was read a second time");
    }

    /// A file changed after the legacy JSON was written is changed to the
    /// refresh that follows the migration. Migrated with the file's current
    /// fingerprint, it looked up to date for good, its old group and path
    /// kept.
    #[test]
    fn a_legacy_index_migrates_with_its_own_fingerprints_not_the_files_current_ones() {
        let root = temp_dir("legacy_index_stale");
        let game = unique_game("legacy_index_stale");
        fs::create_dir_all(root.join("objects")).unwrap();
        let path = root.join("objects/a.model");
        write_fake_tag(&path, *b"hlmt");
        let text = serde_json::to_string(&serde_json::json!({
            "root": root.display().to_string(),
            "entries": [{
                "key": file_entry_key(&path),
                "display_path": "objects/a.model",
                "group_tag": u32::from_be_bytes(*b"hlmt"),
                "group_name": null,
                // What the file was when the JSON was written: not what it is.
                "size": 1,
                "modified_secs": 1,
                "modified_nanos": 0
            }]
        }))
        .unwrap();
        if let Some(parent) = index_path(&game).parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(index_path(&game), text).unwrap();

        let entries = load_entry_index(&game, &root).unwrap();
        let refresh = refresh_entry_index(&game, &root, &TagNameIndex::default()).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(entries.len(), 1);
        assert!(refresh.changed, "the file changed since the JSON was written");
        assert_eq!(refresh.updated, 1);
    }

    /// Group names are shared in memory but stored as the same text: what the
    /// index writes reads back letter for letter, an unnamed entry stays
    /// unnamed, and a name read back is the one shared copy rather than a
    /// fresh allocation per row.
    #[test]
    fn group_names_round_trip_through_the_index_as_the_same_text_and_one_shared_copy() {
        let root = temp_dir("index_group_names");
        let game = unique_game("index_group_names");
        fs::create_dir_all(root.join("objects")).unwrap();
        let entry = |file: &str, group: &[u8; 4], name: Option<&str>| {
            let path = root.join("objects").join(file);
            write_fake_tag(&path, *group);
            TagEntry {
                key: file_entry_key(&path),
                display_path: format!(r"objects\{file}"),
                group_tag: u32::from_be_bytes(*group),
                group_name: name.map(crate::core::source::intern_group_name),
                location: TagEntryLocation::LooseFile(path),
            }
        };
        let saved = vec![
            entry("a.biped", b"bipd", Some("biped")),
            entry("b.biped", b"bipd", Some("biped")),
            entry("c.weird", b"wrd?", Some("Not_A Group.Name")),
            entry("d.unknown", b"unkn", None),
        ];
        save_entry_index(&game, &root, &saved).unwrap();
        let mut loaded = load_entry_index(&game, &root).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        loaded.sort_by(|a, b| a.display_path.cmp(&b.display_path));
        let names: Vec<Option<&str>> = loaded.iter().map(|entry| entry.group_name.as_deref()).collect();
        assert_eq!(names, [Some("biped"), Some("biped"), Some("Not_A Group.Name"), None]);
        let shared = crate::core::source::intern_group_name("biped");
        for entry in &loaded[..2] {
            assert!(Arc::ptr_eq(entry.group_name.as_ref().unwrap(), &shared), "{}", entry.display_path);
        }
    }

    /// A one-row upsert leaves the index's entries as a full rewrite of the
    /// new entry set would, but without fingerprints: it writes no references,
    /// so the next refresh has to read those tags. With a current fingerprint
    /// the refresh reused them and their references were never indexed.
    #[test]
    fn entry_index_upsert_matches_a_full_rewrite_and_leaves_the_tags_to_the_refresh() {
        let root = temp_dir("index_upsert");
        let game = unique_game("index_upsert");
        let rewrite_game = unique_game("index_upsert_rewrite");
        fs::create_dir_all(root.join("objects")).unwrap();
        fs::create_dir_all(root.join("saved")).unwrap();
        write_fake_tag(&root.join("objects/a.model"), *b"hlmt");
        let names = TagNameIndex::default();
        let before = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&game, &root, &before).unwrap();

        // A new file, and an existing file rewritten under the same key.
        write_fake_tag(&root.join("saved/b.shader"), *b"shdr");
        write_fake_tag_with_padding(&root.join("objects/a.model"), *b"hlmt", 16);
        let after = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        for entry in &after {
            assert!(upsert_entry_index_row(&game, &root, entry).unwrap());
        }
        save_entry_index(&rewrite_game, &root, &after).unwrap();

        let upserted = load_entry_index(&game, &root).unwrap();
        let rewritten = load_entry_index(&rewrite_game, &root).unwrap();
        let refresh = refresh_entry_index(&game, &root, &names).unwrap();

        remove_test_index(&game);
        remove_test_index(&rewrite_game);
        fs::remove_dir_all(&root).unwrap();

        let paths = |entries: &[TagEntry]| {
            entries
                .iter()
                .map(|entry| {
                    (
                        entry.key.clone(),
                        entry.display_path.clone(),
                        entry.group_tag,
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(upserted.len(), 2);
        assert_eq!(paths(&upserted), paths(&rewritten));
        assert_eq!((refresh.added, refresh.updated, refresh.removed), (0, 2, 0));
        let mut touched: Vec<String> = refresh.touched_entries().map(|entry| entry.key.clone()).collect();
        touched.sort();
        let mut keys: Vec<String> = after.iter().map(|entry| entry.key.clone()).collect();
        keys.sort();
        assert_eq!(touched, keys, "every upserted tag is read by the refresh");
    }

    /// A refresh names what changed, so only those tags are rewritten: the
    /// rows it writes leave the index exactly as a full rewrite would, and
    /// references are saved per tag only where a reference index exists.
    #[test]
    fn a_refresh_reports_and_persists_only_what_changed() {
        let root = temp_dir("refresh_changes");
        let game = unique_game("refresh_changes");
        let check = unique_game("refresh_changes_check");
        fs::create_dir_all(root.join("objects")).unwrap();
        for name in ["a.model", "b.model", "c.model"] {
            write_fake_tag(&root.join("objects").join(name), *b"hlmt");
        }
        let names = TagNameIndex::default();
        let before = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&game, &root, &before).unwrap();
        let key = |name: &str| {
            before
                .iter()
                .find(|e| e.display_path.ends_with(name))
                .unwrap()
                .key
                .clone()
        };

        write_fake_tag_with_padding(&root.join("objects/b.model"), *b"hlmt", 8);
        fs::remove_file(root.join("objects/c.model")).unwrap();
        write_fake_tag(&root.join("objects/d.model"), *b"hlmt");
        let refresh = refresh_entry_index(&game, &root, &names).unwrap();
        let mut touched: Vec<String> = refresh
            .touched_entries()
            .map(|e| e.display_path.clone())
            .collect();
        touched.sort();

        // Row by row, as the refresh worker writes them.
        for gone in &refresh.removed_keys {
            delete_entry_index_row(&game, &root, gone).unwrap();
        }
        for entry in refresh.touched_entries() {
            upsert_entry_index_row(&game, &root, entry).unwrap();
        }
        let after = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&check, &root, &after).unwrap();
        let patched = load_entry_index(&game, &root).unwrap();
        let rewritten = load_entry_index(&check, &root).unwrap();
        let no_reference_index =
            save_tag_dependencies(&game, &root, &key("a.model"), Some(&[])).unwrap();

        remove_test_index(&game);
        remove_test_index(&check);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(touched, ["objects\\b.model", "objects\\d.model"]);
        assert_eq!(refresh.removed_keys, [key("c.model")]);
        let keys = |entries: &[TagEntry]| entries.iter().map(|e| e.key.clone()).collect::<Vec<_>>();
        assert_eq!(keys(&patched), keys(&rewritten));
        assert!(
            !no_reference_index,
            "no reference index here, so none is started"
        );
    }

    /// One row that names no file must not cost the whole index: the loader
    /// used to return nothing at all, so every other tag was re-probed and the
    /// reference index was lost with it.
    #[test]
    fn an_index_row_without_a_file_key_is_skipped_not_fatal() {
        let root = temp_dir("index_bad_row");
        let game = unique_game("index_bad_row");
        fs::create_dir_all(root.join("objects")).unwrap();
        write_fake_tag(&root.join("objects/a.model"), *b"hlmt");
        let names = TagNameIndex::default();
        let entries = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&game, &root, &entries).unwrap();
        // What New Tag and Blam Import used to register.
        let mut bare = entries[0].clone();
        bare.key = "objects/b.model".to_owned();
        bare.display_path = "objects\\b.model".to_owned();
        assert!(upsert_entry_index_row(&game, &root, &bare).unwrap());

        let loaded = load_entry_index(&game, &root);

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();
        let loaded = loaded.expect("the good rows must still load");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].key, entries[0].key);
    }

    /// With no index for the folder yet, a lone row would load back as a
    /// complete one-tag index, so the upsert must not create one.
    #[test]
    fn entry_index_upsert_never_creates_an_index() {
        let root = temp_dir("index_upsert_absent");
        let game = unique_game("index_upsert_absent");
        fs::create_dir_all(root.join("objects")).unwrap();
        write_fake_tag(&root.join("objects/a.model"), *b"hlmt");
        let names = TagNameIndex::default();
        let entries = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();

        let written = upsert_entry_index_row(&game, &root, &entries[0]).unwrap();
        let loaded = load_entry_index(&game, &root);

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert!(!written);
        assert!(loaded.is_none());
    }

    #[test]
    fn sqlite_entry_index_keeps_multiple_roots_for_same_game() {
        let root_a = temp_dir("sqlite_multi_root_a");
        let root_b = temp_dir("sqlite_multi_root_b");
        let game = unique_game("sqlite_multi_root");
        fs::create_dir_all(root_a.join("objects")).unwrap();
        fs::create_dir_all(root_b.join("levels")).unwrap();
        write_fake_tag(&root_a.join("objects/a.model"), *b"hlmt");
        write_fake_tag(&root_b.join("levels/b.scenario"), *b"scnr");
        let names = TagNameIndex::default();
        let entries_a = scan_folder_subtree_entries(&root_a, Path::new(""), &names).unwrap();
        let entries_b = scan_folder_subtree_entries(&root_b, Path::new(""), &names).unwrap();

        save_entry_index(&game, &root_a, &entries_a).unwrap();
        save_entry_index(&game, &root_b, &entries_b).unwrap();
        let loaded_a = load_entry_index(&game, &root_a).unwrap();
        let loaded_b = load_entry_index(&game, &root_b).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root_a).unwrap();
        fs::remove_dir_all(&root_b).unwrap();

        assert_eq!(loaded_a.len(), 1);
        assert_eq!(loaded_a[0].display_path, "objects\\a.model");
        assert_eq!(loaded_b.len(), 1);
        assert_eq!(loaded_b[0].display_path, "levels\\b.scenario");
    }

    #[test]
    fn sqlite_reverse_dependency_index_round_trips_empty_and_targeted_dependencies() {
        let root = temp_dir("sqlite_reverse");
        let game = unique_game("sqlite_reverse");
        fs::create_dir_all(root.join("objects")).unwrap();
        let tag_key = file_entry_key(&root.join("objects/a.model"));
        let empty_key = file_entry_key(&root.join("objects/empty.model"));
        let mut index = TagDependencies::default();
        index.set_tag_dependencies(
            tag_key.clone(),
            vec![TagDependency {
                group_tag: u32::from_be_bytes(*b"bitm"),
                rel_path: "objects\\tex".to_owned(),
            }],
        );
        index.set_tag_dependencies(empty_key.clone(), Vec::new());

        save_reverse_dependency_index(&game, &root, &index).unwrap();
        let loaded = load_reverse_dependency_index(&game, &root).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(loaded.len(), 2);
        assert!(loaded.contains_tag(&empty_key) && loaded.dependencies_of(&empty_key).is_empty());
        assert_eq!(
            loaded.dependents_for(u32::from_be_bytes(*b"bitm"), "objects\\tex").to_vec(),
            [tag_key]
        );
    }

    /// A tag whose file changed after its references were read is not in the
    /// index that loads, and the others are: it is read again, they are not.
    #[test]
    fn a_changed_tag_is_left_out_of_the_reference_index_that_loads() {
        let root = temp_dir("reference_index_changed");
        let game = unique_game("reference_index_changed");
        fs::create_dir_all(root.join("objects")).unwrap();
        for name in ["a.model", "b.model"] {
            write_fake_tag(&root.join("objects").join(name), *b"hlmt");
        }
        let names = TagNameIndex::default();
        let entries = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&game, &root, &entries).unwrap();
        let mut index = TagDependencies::default();
        index.set_many(entries.iter().map(|entry| (entry.key.clone(), Vec::new())));
        save_reverse_dependency_index(&game, &root, &index).unwrap();

        write_fake_tag_with_padding(&root.join("objects/b.model"), *b"hlmt", 8);
        let loaded = load_reverse_dependency_index(&game, &root).unwrap();
        // A refresh that recorded the change but could not read the tag.
        let changed = entries.iter().find(|entry| entry.display_path.ends_with("b.model")).unwrap();
        upsert_entry_index_row(&game, &root, changed).unwrap();
        let refresh = refresh_entry_index(&game, &root, &names).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();
        let unchanged = entries.iter().find(|entry| entry.display_path.ends_with("a.model")).unwrap();
        assert_eq!(loaded.tag_keys().collect::<Vec<_>>(), [unchanged.key.as_str()]);
        assert_eq!(refresh.touched_entries().map(|entry| entry.key.as_str()).collect::<Vec<_>>(), [changed.key.as_str()]);
    }

    /// Values saved for a kit are found again by a new session: the facts at
    /// the load, the text by a search that reads it from the database. A tag
    /// whose file changed since loses its own and no other.
    #[test]
    fn saved_values_answer_the_next_session_until_their_file_changes() {
        use crate::core::source::values::KitValues;
        use std::sync::atomic::AtomicBool;

        let root = temp_dir("tag_values");
        let game = unique_game("tag_values");
        fs::create_dir_all(root.join("objects")).unwrap();
        write_fake_tag(&root.join("objects/a.model"), *b"hlmt");
        write_fake_tag(&root.join("objects/b.sound"), *b"snd!");
        let names = TagNameIndex::default();
        let entries = scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        save_entry_index(&game, &root, &entries).unwrap();
        let of = |name: &str| entries.iter().find(|entry| entry.display_path.ends_with(name)).unwrap();
        let sound = TagFacts::Sound { class: "ui".to_owned(), compression: "xma".to_owned() };
        let model = TagValues { text: DeflatedText::of("a rifle on a rock"), facts: TagFacts::None };
        let read = [
            (of("a.model").key.clone(), model.clone()),
            (of("b.sound").key.clone(), TagValues { facts: sound.clone(), ..TagValues::default() }),
        ];
        save_tag_values(&game, &root, &read).unwrap();
        let let_go = model.text.bytes();

        let next_session = || {
            let mut values = KitValues::default();
            for (key, row) in load_saved_tag_values(&game, &root).unwrap() {
                values.set(&key, row);
            }
            values
        };
        let search = |values: &KitValues| {
            values.snapshot().search(&entries, "rifle", 10, &|_| true, &AtomicBool::new(false))
        };
        let values = next_session();
        let complete = values.is_complete(&entries);
        let facts = values.facts(&of("b.sound").key).cloned();
        let found = search(&values);
        let text = model.text.unpack();

        // Written again: the row takes the new file's fingerprint, and what
        // was read from the old one goes.
        write_fake_tag_with_padding(&root.join("objects/a.model"), *b"hlmt", 8);
        upsert_entry_with_row(&game, &root, of("a.model"), Some(&KitTagRow::default())).unwrap();
        let changed = next_session();
        let unknown: Vec<String> = changed.unknown(&entries).map(|entry| entry.key.clone()).collect();
        // The first session did not hear of it: its search finds no text,
        // and the tag is read again rather than missed from then on.
        let stale = search(&values);
        let noticed: Vec<String> = values.unknown(&entries).map(|entry| entry.key.clone()).collect();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(let_go, 0, "the database has the text now");
        assert!(complete);
        assert_eq!(facts, Some(sound));
        let place = entries.iter().position(|entry| entry.display_path.ends_with("a.model")).unwrap();
        assert_eq!(found, [(place, "a rifle on a rock".to_owned())]);
        assert_eq!(text, "a rifle on a rock", "read back from the database");
        assert_eq!(unknown, [of("a.model").key.clone()]);
        assert!(stale.is_empty());
        assert_eq!(noticed, [of("a.model").key.clone()]);
    }

    /// Values are not kept for another state of the file than they were read
    /// from.
    #[test]
    fn values_of_an_older_file_are_not_saved() {
        let root = temp_dir("tag_values_stale");
        let game = unique_game("tag_values_stale");
        fs::create_dir_all(root.join("objects")).unwrap();
        write_fake_tag(&root.join("objects/a.model"), *b"hlmt");
        let entries = scan_folder_subtree_entries(&root, Path::new(""), &TagNameIndex::default()).unwrap();
        save_entry_index(&game, &root, &entries).unwrap();
        // The file changes; the row does not know of it yet.
        write_fake_tag_with_padding(&root.join("objects/a.model"), *b"hlmt", 8);
        let read = [(
            entries[0].key.clone(),
            TagValues { text: DeflatedText::of("new text"), facts: TagFacts::None },
        )];
        save_tag_values(&game, &root, &read).unwrap();
        let values = load_saved_tag_values(&game, &root).unwrap();

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();
        assert!(values.is_empty(), "{values:?}");
        assert_eq!(read[0].1.text.unpack(), "new text", "still held here");
    }

    #[test]
    fn text_snapshots_keep_their_source_when_a_second_game_indexes_the_folder() {
        let root = temp_dir("tag_values_source");
        let first = unique_game("tag_values_first");
        let second = unique_game("tag_values_second");
        fs::create_dir_all(&root).unwrap();
        write_fake_tag(&root.join("crate.model"), *b"hlmt");
        let entries = scan_folder_subtree_entries(&root, Path::new(""), &TagNameIndex::default()).unwrap();
        let key = &entries[0].key;
        for (game, text) in [(&first, "first source"), (&second, "second source")] {
            save_entry_index(game, &root, &entries).unwrap();
            let row = TagValues { text: DeflatedText::of(text), facts: TagFacts::None };
            save_tag_values(game, &root, &[(key.clone(), row)]).unwrap();
        }

        for (game, expected) in [(&first, "first source"), (&second, "second source")] {
            let values = load_saved_tag_values(game, &root).unwrap();
            assert_eq!(values[0].1.text.unpack(), expected);
        }
        remove_test_index(&first);
        remove_test_index(&second);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_outdated_reference_build_does_not_replace_links_saved_for_the_current_file() {
        use std::sync::atomic::AtomicBool;

        let root = temp_dir("reference_rows_race");
        let game = unique_game("reference_rows_race");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("crate.model");
        write_fake_tag(&path, *b"hlmt");
        let entries = scan_folder_subtree_entries(&root, Path::new(""), &TagNameIndex::default()).unwrap();
        save_entry_index(&game, &root, &entries).unwrap();
        let entry = &entries[0];
        let old = ReadStamp::take(entry);
        let dependency = |name: &str| TagDependency {
            group_tag: u32::from_be_bytes(*b"mode"), rel_path: name.to_owned(),
        };
        let mut stale = TagDependencies::default();
        stale.set_tag_dependencies(entry.key.clone(), [dependency("old")]);

        write_fake_tag_with_padding(&path, *b"hlmt", 8);
        let mut current = TagDependencies::default();
        current.set_tag_dependencies(entry.key.clone(), [dependency("current")]);
        save_entry_index(&game, &root, &entries).unwrap();
        save_reference_rows(
            &game, &root, &current, &[(entry, ReadStamp::take(entry))], &AtomicBool::new(false),
        ).unwrap();
        save_reference_rows(&game, &root, &stale, &[(entry, old)], &AtomicBool::new(false)).unwrap();

        let loaded = load_reverse_dependency_index(&game, &root).unwrap();
        assert_eq!(loaded.dependencies_of(&entry.key).to_vec(), [dependency("current")]);
        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();
    }

    /// Deleting one tag takes its references out of the saved reverse index,
    /// so the next launch does not load it back as a referrer.
    #[test]
    fn deleting_a_tags_row_removes_its_saved_references() {
        let root = temp_dir("delete_row_references");
        let game = unique_game("delete_row_references");
        fs::create_dir_all(root.join("objects")).unwrap();
        let tag_key = file_entry_key(&root.join("objects/a.model"));
        let mut index = TagDependencies::default();
        index.set_tag_dependencies(
            tag_key.clone(),
            vec![TagDependency {
                group_tag: u32::from_be_bytes(*b"bitm"),
                rel_path: "objects\\tex".to_owned(),
            }],
        );
        // A second tag keeps the index non-empty once the first is gone.
        let kept_key = file_entry_key(&root.join("objects/b.model"));
        index.set_tag_dependencies(kept_key.clone(), Vec::new());
        save_reverse_dependency_index(&game, &root, &index).unwrap();

        let deleted = delete_entry_index_row(&game, &root, &tag_key).unwrap();
        let loaded = load_reverse_dependency_index(&game, &root);

        remove_test_index(&game);
        fs::remove_dir_all(&root).unwrap();

        assert!(deleted, "the folder has an index, so the row delete ran");
        let loaded = loaded.expect("the reverse index is still there");
        assert!(loaded.contains_tag(&kept_key), "the other tag is untouched");
        assert_eq!(loaded.len(), 1, "only the other tag is indexed");
        assert!(
            loaded
                .dependents_for(u32::from_be_bytes(*b"bitm"), "objects\\tex")
                .is_empty(),
            "the deleted tag still refers to what it pointed at"
        );
    }
}
