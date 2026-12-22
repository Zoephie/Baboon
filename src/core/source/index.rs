//! Persistent entry and reverse-dependency indexes.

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

/// Record one tag in an index that already exists, replacing any row with the
/// same key. Returns `false` without writing when `root` has no index yet: a
/// single row would otherwise load back as a complete one-tag index.
///
/// This is what a single-file change on the UI thread should call —
/// [`save_entry_index`] rewrites every row and stats every tag file.
///
/// The row is written without a fingerprint. No references are written with
/// it, and a current fingerprint would tell the next refresh the tag is up to
/// date, so its references would never be read. Without one the refresh
/// probes the file, reads its references and records both together.
pub fn upsert_entry_index_row(game: &str, root: &Path, entry: &TagEntry) -> Result<bool> {
    let conn = open_index_db()?;
    let Some(source_id) = source_id(&conn, game, root)? else {
        return Ok(false);
    };
    upsert_entry_row(&conn, source_id, root, entry, RowFingerprint::Unknown)?;
    Ok(true)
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
pub struct ReadStamp(Option<EntryFingerprint>);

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
}

/// What an `entries` row records for its file's fingerprint.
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

/// Record one tag's index row and its references together, in one
/// transaction: [`upsert_entry_index_row`] and [`save_tag_dependencies`] at
/// once. `references` is `None` to leave the tag's references as they are.
///
/// The row holds the file's fingerprint, which is what tells the next refresh
/// the tag is up to date. Written apart, a failure between the two left the
/// fingerprint current over references that were not, which no later refresh
/// would notice. Together, a failure leaves both as they were, and the next
/// refresh sees the change again. Whether it wrote (`false` when `root` has no
/// index yet).
pub fn upsert_entry_with_dependencies(
    game: &str,
    root: &Path,
    entry: &TagEntry,
    references: Option<&[TagDependency]>,
) -> Result<bool> {
    let mut conn = open_index_db()?;
    let Some(source_id) = source_id(&conn, game, root)? else {
        return Ok(false);
    };
    let tx = conn
        .transaction()
        .context("begin entry and dependency transaction")?;
    upsert_entry_row(&tx, source_id, root, entry, RowFingerprint::Current)?;
    if let Some(references) = references {
        replace_tag_dependencies(&tx, source_id, &entry.key, Some(references))?;
    }
    tx.commit().context("commit entry and dependencies")?;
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
    // Acquire the writer before reading cache membership. A deferred WAL
    // transaction can fail to upgrade after another worker commits.
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .context("begin refactor index update")?;
    let has_index: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM indexed_tags WHERE source_id = ?1)",
        params![source_id], |row| row.get(0),
    )?;
    if !has_index { return Ok(false); }
    let saved_keys = {
        let mut statement = tx.prepare("SELECT tag_key FROM indexed_tags WHERE source_id = ?1")?;
        statement.query_map(params![source_id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<HashSet<_>>>()?
    };
    for (key, deps) in index.tags() {
        if !saved_keys.contains(key) {
            replace_tag_dependencies_unchecked(&tx, source_id, key, Some(deps))?;
        }
    }
    for key in saved_keys.iter().filter(|key| !index.contains_tag(key)) {
        replace_tag_dependencies_unchecked(&tx, source_id, key, None)?;
    }
    // Insert new keys first, so the index never empties partway through a
    // one-tag rename.
    for entry in changed.iter().filter(|entry| index.contains_tag(&entry.key)) {
        upsert_entry_row(&tx, source_id, root, entry, RowFingerprint::Current)?;
        replace_tag_dependencies_unchecked(&tx, source_id, &entry.key, Some(index.dependencies_of(&entry.key)))?;
    }
    for entry in changed.iter().filter(|entry| !index.contains_tag(&entry.key)) {
        // Do not advance the fingerprint of a tag whose references could not
        // be read. The next refresh must still retry it.
        replace_tag_dependencies_unchecked(&tx, source_id, &entry.key, None)?;
    }
    for key in removed {
        tx.execute("DELETE FROM entries WHERE source_id = ?1 AND key = ?2", params![source_id, key])?;
        replace_tag_dependencies_unchecked(&tx, source_id, key, None)?;
    }
    tx.commit().context("commit refactor index update")?;
    Ok(true)
}

/// Writes many tags' rows and references through one connection: what a
/// refresh that found many changed tags uses. Each tag still goes in its own
/// transaction, as [`upsert_entry_with_dependencies`] does. Opening the index
/// for every tag reran its pragmas and schema each time, half of what a
/// refresh after a checkout spent.
pub struct EntryIndexWriter {
    conn: Connection,
    source_id: i64,
}

impl EntryIndexWriter {
    /// The writer for `root`'s index, or `None` when it has no index yet (see
    /// [`upsert_entry_index_row`]).
    pub fn open(game: &str, root: &Path) -> Result<Option<Self>> {
        let conn = open_index_db()?;
        let Some(source_id) = source_id(&conn, game, root)? else {
            return Ok(None);
        };
        Ok(Some(Self { conn, source_id }))
    }

    /// [`upsert_entry_with_dependencies`], through this writer, recording the
    /// fingerprint `stamp` took before `references` were read.
    pub fn upsert_with_dependencies(
        &mut self,
        root: &Path,
        entry: &TagEntry,
        references: Option<&[TagDependency]>,
        stamp: ReadStamp,
    ) -> Result<()> {
        let tx = self
            .conn
            .transaction()
            .context("begin entry and dependency transaction")?;
        upsert_entry_row(&tx, self.source_id, root, entry, RowFingerprint::Stamped(stamp))?;
        if let Some(references) = references {
            replace_tag_dependencies(&tx, self.source_id, &entry.key, Some(references))?;
        }
        tx.commit().context("commit entry and dependencies")
    }

    /// Remove one tag's index row and its references in one transaction.
    pub fn delete_with_dependencies(&mut self, key: &str) -> Result<()> {
        let tx = self
            .conn
            .transaction()
            .context("begin entry and dependency removal")?;
        tx.execute(
            "DELETE FROM entries WHERE source_id = ?1 AND key = ?2",
            params![self.source_id, key],
        )
        .context("delete entry index row")?;
        replace_tag_dependencies(&tx, self.source_id, key, None)?;
        tx.commit().context("commit entry and dependency removal")
    }
}

fn upsert_entry_row(
    conn: &Connection,
    source_id: i64,
    root: &Path,
    entry: &TagEntry,
    fingerprint: RowFingerprint,
) -> Result<()> {
    let mut upsert = conn
        .prepare(
            "INSERT INTO entries (
                source_id, key, rel_path, display_path, group_tag, group_name,
                size, modified_secs, modified_nanos
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(source_id, key) DO UPDATE SET
                rel_path = excluded.rel_path,
                display_path = excluded.display_path,
                group_tag = excluded.group_tag,
                group_name = excluded.group_name,
                size = excluded.size,
                modified_secs = excluded.modified_secs,
                modified_nanos = excluded.modified_nanos",
        )
        .context("prepare entry index upsert")?;
    execute_entry_row(&mut upsert, source_id, root, entry, fingerprint).context("upsert entry index row")?;
    Ok(())
}

/// Remove one tag's row from an existing index, with its references, in one
/// transaction. Like [`upsert_entry_index_row`], a folder with no index is
/// left without one.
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
    /// [`upsert_entry_index_row`].
    Upsert { game: GameId, root: PathBuf, entry: TagEntry },
    /// [`delete_entry_index_row`].
    Delete { game: GameId, root: PathBuf, key: String },
}

impl IndexRowWrite {
    fn run(self) -> Result<bool> {
        match self {
            IndexRowWrite::Upsert { game, root, entry } => upsert_entry_index_row(game.as_str(), &root, &entry),
            IndexRowWrite::Delete { game, root, key } => delete_entry_index_row(game.as_str(), &root, &key),
        }
    }

    /// Run it, and report a failure to `notices`. The row is a cache: a
    /// failed write leaves it stale until the next refresh rewrites it from
    /// the files, which is what the notice says.
    fn run_reporting(self, notices: &super::SourceNotices) {
        let what = match &self {
            IndexRowWrite::Upsert { entry, .. } => entry.display_path.clone(),
            IndexRowWrite::Delete { key, .. } => key.clone(),
        };
        if let Err(error) = self.run() {
            notices.push(format!(
                "Could not update the tag index for {what} ({error:#}); it catches up at the next refresh."
            ));
        }
    }
}

enum IndexRowMessage {
    /// A write, and the notices of the source it was made for.
    Write(IndexRowWrite, super::SourceNotices),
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
                        IndexRowMessage::Write(write, notices) => write.run_reporting(&notices),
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
    let sender = index_row_writer().sender.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Err(std::sync::mpsc::SendError(IndexRowMessage::Write(write, notices))) =
        sender.send(IndexRowMessage::Write(write, notices.clone()))
    {
        drop(sender);
        write.run_reporting(&notices);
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
    write.run_reporting(notices);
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

/// Replace one tag's rows in an existing reverse-dependency index, or remove
/// them (`deps: None`). Like [`upsert_entry_index_row`], it does nothing for a
/// folder with no reference index, since a partial graph would load back as a
/// complete one. Whether it wrote.
///
/// Only tests write references alone now: the app writes them with the tag's
/// row, through [`upsert_entry_with_dependencies`].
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
    let tx = conn
        .transaction()
        .context("begin tag dependency transaction")?;
    let wrote = replace_tag_dependencies(&tx, source_id, tag_key, deps)?;
    tx.commit().context("commit tag dependencies")?;
    Ok(wrote)
}

/// [`save_tag_dependencies`] inside a transaction the caller commits.
fn replace_tag_dependencies(
    tx: &Connection,
    source_id: i64,
    tag_key: &str,
    deps: Option<&[TagDependency]>,
) -> Result<bool> {
    let has_index: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM indexed_tags WHERE source_id = ?1)",
            params![source_id],
            |row| row.get(0),
        )
        .context("query reverse dependency index")?;
    if !has_index {
        return Ok(false);
    }
    replace_tag_dependencies_unchecked(tx, source_id, tag_key, deps)?;
    Ok(true)
}

/// [`replace_tag_dependencies`] for a caller that has already checked the
/// source has a reverse-dependency index.
fn replace_tag_dependencies_unchecked(
    tx: &Connection,
    source_id: i64,
    tag_key: &str,
    deps: Option<&[TagDependency]>,
) -> Result<()> {
    tx.execute(
        "DELETE FROM dependencies WHERE source_id = ?1 AND tag_key = ?2",
        params![source_id, tag_key],
    )
    .context("clear tag dependency rows")?;
    tx.execute(
        "DELETE FROM indexed_tags WHERE source_id = ?1 AND tag_key = ?2",
        params![source_id, tag_key],
    )
    .context("clear indexed tag row")?;
    if let Some(deps) = deps {
        tx.execute(
            "INSERT OR IGNORE INTO indexed_tags (source_id, tag_key) VALUES (?1, ?2)",
            params![source_id, tag_key],
        )
        .context("insert indexed tag row")?;
        let mut insert = tx
            .prepare(
                "INSERT OR IGNORE INTO dependencies (
                    source_id, tag_key, dep_group_tag, dep_rel_path
                 ) VALUES (?1, ?2, ?3, ?4)",
            )
            .context("prepare tag dependency insert")?;
        for dep in deps {
            insert
                .execute(params![
                    source_id,
                    tag_key,
                    i64::from(dep.group_tag),
                    &dep.rel_path
                ])
                .context("insert tag dependency row")?;
        }
    }
    Ok(())
}

/// Run an `entries` insert (or upsert) statement for one tag, filling its
/// nine columns in table order.
fn execute_entry_row(
    statement: &mut rusqlite::Statement<'_>,
    source_id: i64,
    root: &Path,
    entry: &TagEntry,
    fingerprint: RowFingerprint,
) -> rusqlite::Result<usize> {
    #[cfg(test)]
    ENTRY_INDEX_WRITES.with(|writes| {
        if let Some(writes) = writes.borrow_mut().as_mut() { writes.push(entry.key.clone()); }
    });
    let rel_path = entry_relative_path(root, entry)
        .map(|path| path_to_display(&path))
        .unwrap_or_default();
    let fingerprint = match fingerprint {
        RowFingerprint::Current => {
            entry_file_path(entry).and_then(|path| file_fingerprint(path).ok().flatten())
        }
        RowFingerprint::Stamped(ReadStamp(fingerprint)) => fingerprint,
        RowFingerprint::Unknown => None,
    };
    statement.execute(params![
        source_id,
        &entry.key,
        rel_path,
        &entry.display_path,
        i64::from(entry.group_tag),
        entry.group_name.as_deref(),
        fingerprint.map(|fp| fp.size as i64),
        fingerprint.map(|fp| fp.modified_secs as i64),
        fingerprint.map(|fp| i64::from(fp.modified_nanos)),
    ])
}

/// Load a previously saved index for `game`. Returns `None` if no file exists,
/// it can't be parsed, or it was saved for a different `root` folder (the keys
/// are absolute paths, so the index is only valid for its original root).
pub fn load_entry_index(game: &str, root: &Path) -> Option<Vec<TagEntry>> {
    flush_index_row_writes();
    if let Some((entries, _)) = load_entry_index_from_db(game, root) {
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
    let (cached_entries, cached_fingerprints) = load_entry_index_from_db(game, root)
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
    by_rel: &'a HashMap<String, TagEntry>,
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
        if let Some(found) = self.by_rel.get_key_value(rel) {
            return Some(found);
        }
        self.by_folded
            .get(&rel.to_ascii_lowercase())?
            .iter()
            .find(|spelling| !self.walked.contains(spelling.as_str()))
            .and_then(|spelling| self.by_rel.get_key_value(spelling.as_str()))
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
                entry.clone(),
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
        .map(|count| count.get())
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

/// Persists both directions of a source-scoped dependency index atomically.
pub fn save_reverse_dependency_index(
    game: &str,
    root: &Path,
    index: &TagDependencies,
) -> Result<()> {
    save_reverse_dependency_index_to_db(game, root, index)
}

/// Loads a dependency index only when its canonical source root still matches.
pub fn load_reverse_dependency_index(game: &str, root: &Path) -> Option<TagDependencies> {
    flush_index_row_writes();
    if let Some(index) = load_reverse_dependency_index_from_db(game, root) {
        return Some(index);
    }
    if legacy_imported(game, root, LegacyIndex::ReverseDependencies) {
        return None;
    }
    let index = load_reverse_dependency_index_from_json(game, root)?;
    if save_reverse_dependency_index_to_db(game, root, &index).is_ok() {
        mark_legacy_imported(game, root, LegacyIndex::ReverseDependencies);
    }
    Some(index)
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
    let mut index = TagDependencies::default();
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
        index.set_tag_dependencies(key, deps);
    }
    Some(index)
}

pub(super) fn open_index_db() -> Result<Connection> {
    let path = index_db_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).context("create index db dir")?;
    }
    let conn =
        Connection::open(&path).with_context(|| format!("open index db {}", path.display()))?;
    // Per connection, so set on every open.
    conn.pragma_update(None, "synchronous", "NORMAL")
        .context("set index db synchronous mode")?;
    conn.pragma_update(None, "foreign_keys", "ON")
        .context("enable index db foreign keys")?;
    // The mode and the tables live in the file: once a file has them, as its
    // `user_version` records, the single-row writes the UI thread makes skip
    // the lock and the schema batch rather than repeating them every call.
    let layout: i64 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .context("read index db layout")?;
    if layout == INDEX_DB_LAYOUT {
        return Ok(conn);
    }
    // Switching to WAL needs the file to itself, and that request can fail at
    // once with "database is locked", busy timeout or not, when another
    // connection is using it; workers opening a fresh database together raced
    // to do it. Its failures used to be dropped and are reported now. The
    // switch is made under a process-wide lock, and only when the file is
    // not in WAL mode already (it stays in WAL once switched).
    static SWITCH_TO_WAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let switching = SWITCH_TO_WAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let journal_mode: String = conn
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .context("read index db journal mode")?;
    if !journal_mode.eq_ignore_ascii_case("wal") {
        conn.pragma_update(None, "journal_mode", "WAL")
            .context("enable index db WAL mode")?;
    }
    drop(switching);
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS sources (
            id INTEGER PRIMARY KEY,
            game TEXT NOT NULL,
            root_key TEXT NOT NULL,
            schema_version INTEGER NOT NULL DEFAULT 1,
            updated_at INTEGER NOT NULL DEFAULT 0,
            UNIQUE(game, root_key)
        );
        CREATE TABLE IF NOT EXISTS entries (
            source_id INTEGER NOT NULL,
            key TEXT NOT NULL,
            rel_path TEXT NOT NULL,
            display_path TEXT NOT NULL,
            group_tag INTEGER NOT NULL,
            group_name TEXT,
            size INTEGER,
            modified_secs INTEGER,
            modified_nanos INTEGER,
            PRIMARY KEY(source_id, key),
            FOREIGN KEY(source_id) REFERENCES sources(id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS dependencies (
            source_id INTEGER NOT NULL,
            tag_key TEXT NOT NULL,
            dep_group_tag INTEGER NOT NULL,
            dep_rel_path TEXT NOT NULL,
            PRIMARY KEY(source_id, tag_key, dep_group_tag, dep_rel_path),
            FOREIGN KEY(source_id) REFERENCES sources(id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS indexed_tags (
            source_id INTEGER NOT NULL,
            tag_key TEXT NOT NULL,
            PRIMARY KEY(source_id, tag_key),
            FOREIGN KEY(source_id) REFERENCES sources(id) ON DELETE CASCADE
        );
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
        CREATE INDEX IF NOT EXISTS entries_by_source_rel ON entries(source_id, rel_path);
        CREATE INDEX IF NOT EXISTS deps_by_target ON dependencies(source_id, dep_group_tag, dep_rel_path);
        CREATE INDEX IF NOT EXISTS deps_by_tag ON dependencies(source_id, tag_key);
        "#,
    )
    .context("initialize index db schema")?;
    conn.pragma_update(None, "user_version", INDEX_DB_LAYOUT)
        .context("record index db layout")?;
    Ok(conn)
}

/// What [`open_index_db`] has set up in a file, kept in its `user_version`.
/// Raise it whenever the schema batch changes, so files made before the
/// change run the batch once more.
const INDEX_DB_LAYOUT: i64 = 2;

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
    let tx = conn
        .transaction()
        .context("begin entry index transaction")?;
    let source_id = ensure_source_id(&tx, game, root)?;
    tx.execute(
        "DELETE FROM entries WHERE source_id = ?1",
        params![source_id],
    )
    .context("clear entry index rows")?;
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO entries (
                    source_id, key, rel_path, display_path, group_tag, group_name,
                    size, modified_secs, modified_nanos
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )
            .context("prepare entry index insert")?;
        for entry in entries {
            execute_entry_row(&mut insert, source_id, root, entry, fingerprint(entry))
                .context("insert entry index row")?;
        }
    }
    tx.commit().context("commit entry index transaction")?;
    Ok(())
}

fn load_entry_index_from_db(
    game: &str,
    root: &Path,
) -> Option<(Vec<TagEntry>, HashMap<String, EntryFingerprint>)> {
    let conn = open_index_db().ok()?;
    load_entry_index_from_conn(&conn, game, root)
}

/// The rows saved for `game` at `root` in an open index database.
fn load_entry_index_from_conn(
    conn: &Connection,
    game: &str,
    root: &Path,
) -> Option<(Vec<TagEntry>, HashMap<String, EntryFingerprint>)> {
    let source_id = source_id(conn, game, root).ok().flatten()?;
    let mut stmt = conn
        .prepare(
            "SELECT key, rel_path, display_path, group_tag, group_name,
                    size, modified_secs, modified_nanos
             FROM entries
             WHERE source_id = ?1
             ORDER BY display_path COLLATE NOCASE, key COLLATE NOCASE",
        )
        .ok()?;
    let rows = stmt
        .query_map(params![source_id], |row| {
            let key: String = row.get(0)?;
            let rel_path: String = row.get(1)?;
            let display_path: String = row.get(2)?;
            let group_tag: i64 = row.get(3)?;
            let group_name = row.get::<_, Option<String>>(4)?.as_deref().map(crate::core::source::intern_group_name);
            let size: Option<i64> = row.get(5)?;
            let modified_secs: Option<i64> = row.get(6)?;
            let modified_nanos: Option<i64> = row.get(7)?;
            let location =
                file_key_path(&key).map(|abs| TagEntryLocation::LooseFile(abs.to_path_buf()));
            // A value out of its type's range is a corrupt row, never
            // silently truncated into some other value.
            let fingerprint = match (size, modified_secs, modified_nanos) {
                (Some(size), Some(modified_secs), Some(modified_nanos)) => {
                    match (u64::try_from(size), u64::try_from(modified_secs), u32::try_from(modified_nanos)) {
                        (Ok(size), Ok(modified_secs), Ok(modified_nanos)) => {
                            Some(EntryFingerprint { size, modified_secs, modified_nanos })
                        }
                        _ => None,
                    }
                }
                _ => None,
            };
            let group_tag = u32::try_from(group_tag).ok();
            Ok((
                location.zip(group_tag).map(|(location, group_tag)| TagEntry {
                    key,
                    display_path,
                    group_tag,
                    group_name,
                    location,
                }),
                rel_path,
                fingerprint,
            ))
        })
        .ok()?;
    let mut entries = Vec::new();
    let mut fingerprints = HashMap::new();
    for row in rows {
        let (entry, rel_path, fingerprint) = row.ok()?;
        // A row whose key names no file (older New Tag / Blam Import wrote bare
        // display paths) is skipped, not fatal: failing here threw the whole
        // index away over one tag. Its file is still on disk, so the next
        // refresh finds it as added and writes it back with a proper key.
        let Some(entry) = entry else {
            continue;
        };
        if !rel_path.is_empty()
            && let Some(fingerprint) = fingerprint
        {
            fingerprints.insert(rel_path.to_ascii_lowercase(), fingerprint);
        }
        entries.push(entry);
    }
    // SQL's NOCASE order is not the natural order every source keeps its
    // entries in (a separator sorts differently), and `insert_entry_sorted`
    // relies on that order to put a new tag beside its neighbours.
    entries.sort_by_cached_key(|entry| natural_key(&entry.display_path));
    Some((entries, fingerprints))
}

fn save_reverse_dependency_index_to_db(
    game: &str,
    root: &Path,
    index: &TagDependencies,
) -> Result<()> {
    let mut conn = open_index_db()?;
    let tx = conn
        .transaction()
        .context("begin reverse dependency index transaction")?;
    let source_id = ensure_source_id(&tx, game, root)?;
    tx.execute(
        "DELETE FROM dependencies WHERE source_id = ?1",
        params![source_id],
    )
    .context("clear reverse dependency rows")?;
    tx.execute(
        "DELETE FROM indexed_tags WHERE source_id = ?1",
        params![source_id],
    )
    .context("clear indexed tag rows")?;
    {
        let mut insert_tag = tx
            .prepare(
                "INSERT OR IGNORE INTO indexed_tags (source_id, tag_key)
                 VALUES (?1, ?2)",
            )
            .context("prepare indexed tag insert")?;
        let mut insert = tx
            .prepare(
                "INSERT OR IGNORE INTO dependencies (
                    source_id, tag_key, dep_group_tag, dep_rel_path
                 ) VALUES (?1, ?2, ?3, ?4)",
            )
            .context("prepare reverse dependency insert")?;
        for (tag_key, deps) in index.tags() {
            insert_tag
                .execute(params![source_id, tag_key])
                .context("insert indexed tag row")?;
            for dep in deps {
                insert
                    .execute(params![
                        source_id,
                        tag_key,
                        i64::from(dep.group_tag),
                        &dep.rel_path,
                    ])
                    .context("insert reverse dependency row")?;
            }
        }
    }
    tx.commit()
        .context("commit reverse dependency index transaction")?;
    Ok(())
}

fn load_reverse_dependency_index_from_db(
    game: &str,
    root: &Path,
) -> Option<TagDependencies> {
    let conn = open_index_db().ok()?;
    let source_id = source_id(&conn, game, root).ok().flatten()?;
    let mut tags_stmt = conn
        .prepare(
            "SELECT tag_key
             FROM indexed_tags
             WHERE source_id = ?1
             ORDER BY tag_key COLLATE NOCASE",
        )
        .ok()?;
    let tag_rows = tags_stmt
        .query_map(params![source_id], |row| row.get::<_, String>(0))
        .ok()?;
    let mut grouped: BTreeMap<String, Vec<TagDependency>> = BTreeMap::new();
    for row in tag_rows {
        grouped.entry(row.ok()?).or_default();
    }
    let mut stmt = conn
        .prepare(
            "SELECT tag_key, dep_group_tag, dep_rel_path
             FROM dependencies
             WHERE source_id = ?1
             ORDER BY tag_key COLLATE NOCASE, dep_group_tag, dep_rel_path COLLATE NOCASE",
        )
        .ok()?;
    let rows = stmt
        .query_map(params![source_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?))
        })
        .ok()?;
    for row in rows {
        let (tag_key, group_tag, rel_path) = row.ok()?;
        // A group tag out of range is a corrupt row, not some other group.
        let Ok(group_tag) = u32::try_from(group_tag) else {
            continue;
        };
        grouped.entry(tag_key).or_default().push(TagDependency { group_tag, rel_path });
    }
    if grouped.is_empty() {
        return None;
    }
    let mut index = TagDependencies::default();
    for (tag_key, deps) in grouped {
        index.set_tag_dependencies(tag_key, deps);
    }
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
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('sources', 'entries', 'dependencies', 'indexed_tags', 'legacy_imports')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(tables, 5);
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
        let conn = Connection::open_with_flags(
            samples().join("index/indexes.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("open the sample index");
        for (game, root) in [
            ("halo4_mcc", "/Users/me/Kits/H4EK/tags"),
            ("haloreach_mcc", "C:/Kits/HREK/tags"),
            ("haloreach_mcc", r"C:\KITS\hrek\TAGS"),
        ] {
            assert!(load_entry_index_from_conn(&conn, game, Path::new(root)).is_none(), "{game}");
        }
    }

    /// The sample database through the real row decoder. A row whose key names
    /// no file (a bare key from before `file:`) is skipped, not fatal.
    #[test]
    fn compat_index_database_rows() {
        let conn = Connection::open_with_flags(
            samples().join("index/indexes.v2.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("open the sample index");
        let display = load_entry_index_from_conn(&conn, "halo4_mcc", Path::new("/Users/me/Kits/H4EK/tags"))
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
            load_entry_index_from_conn(&conn, game, Path::new(root)).map(|(entries, fingerprints)| {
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
        writer.upsert_with_dependencies(&root, &entry, Some(&[]), stamp).unwrap();
        drop(writer);

        let (_, fingerprints) = load_entry_index_from_db(game, &root).unwrap();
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
        let upsert = |entry: &TagEntry| IndexRowWrite::Upsert { game: game_id, root: root.clone(), entry: entry.clone() };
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
        assert_eq!(loaded.dependencies_of(&empty_key), &[]);
        assert_eq!(
            loaded.dependents_for(u32::from_be_bytes(*b"bitm"), "objects\\tex"),
            &[tag_key]
        );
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
        assert_eq!(loaded.dependencies_of(&kept_key), &[], "the other tag is untouched");
        assert_eq!(loaded.len(), 1, "only the other tag is indexed");
        assert!(
            loaded
                .dependents_for(u32::from_be_bytes(*b"bitm"), "objects\\tex")
                .is_empty(),
            "the deleted tag still refers to what it pointed at"
        );
    }
}
