//! Writing a generated SQLite artifact (`docs/script_docs.sqlite3`,
//! `tag_compat.sqlite3`) so a failed or interrupted build leaves the
//! committed file as it was.
//!
//! Both build tools bring this file in with `#[path]`. The database is built
//! in a unique temp file beside the output (the engine's
//! [`blam_tags::io::atomic`] naming), inside one transaction, and renamed over
//! the output only once that transaction has committed; on any error the
//! temp file is removed.

use std::path::Path;

use blam_tags::io::atomic::{self, Commit};
use rusqlite::{Connection, Transaction};

/// Build `output`: create the schema with `schema`, run `fill` in one
/// transaction, commit, run `finish_sql` (`ANALYZE; VACUUM;` for a smaller
/// file with planner statistics, or nothing), then replace `output` with it.
pub fn write_sqlite_artifact(
    output: &Path,
    schema: impl FnOnce(&Connection) -> rusqlite::Result<()>,
    fill: impl FnOnce(&Transaction) -> Result<(), String>,
    finish_sql: &str,
) -> Result<(), String> {
    atomic::create_parent_dir(output).map_err(|e| e.to_string())?;
    let (temp, file) = atomic::create_temp_sibling(output).map_err(|e| e.to_string())?;
    // SQLite opens the empty file as a new database.
    drop(file);
    let result = (|| {
        let mut connection = Connection::open(&temp).map_err(|e| e.to_string())?;
        schema(&connection).map_err(|e| e.to_string())?;
        let transaction = connection.transaction().map_err(|e| e.to_string())?;
        fill(&transaction)?;
        transaction.commit().map_err(|e| e.to_string())?;
        connection.execute_batch(finish_sql).map_err(|e| e.to_string())?;
        connection.close().map_err(|(_, e)| e.to_string())?;
        atomic::commit_temp(&temp, output, Commit::Rename).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}
