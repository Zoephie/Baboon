//! The `.baboon` SQLite file: write, save, read, load, upgrade and history.

use super::*;

/// Bring the history tables in line with `snapshot`, writing only what is
/// not already there. Anything but a session file carries no history.
pub(super) fn write_history(
    transaction: &rusqlite::Transaction<'_>,
    snapshot: &CampaignProjectSnapshot,
    on_disk: Option<&SavedProjectState>,
    scope: ProjectScope,
) -> Result<(), String> {
    let failed = |error: rusqlite::Error| format!("Could not write project history: {error}");
    // Rows in the table older builds wrote: this file's history is there, in a
    // shape `on_disk` does not describe. Rewritten whole into `history_steps`,
    // and cleared, in this same transaction.
    let legacy = transaction
        .query_row("SELECT EXISTS (SELECT 1 FROM history)", [], |row| {
            row.get::<_, bool>(0)
        })
        .map_err(failed)?;
    let known = on_disk
        .filter(|_| !legacy && scope == ProjectScope::Session)
        .map(|on_disk| &on_disk.history_rows);
    if legacy {
        transaction
            .execute("DELETE FROM history", [])
            .map_err(failed)?;
    }
    let Some(known) = known else {
        transaction
            .execute("DELETE FROM history_steps", [])
            .map_err(failed)?;
        if scope == ProjectScope::Session {
            for ((identity, _), (is_redo, position), step) in history_rows(snapshot) {
                insert_history_step(transaction, identity, step, is_redo, position)?;
            }
        }
        return Ok(());
    };
    // Only the rows: the whole of `digests()` also rebuilds the overlay map
    // and hashes the history again, neither of which this needs.
    let wanted = history_row_map(snapshot);
    for (identity, steps) in known {
        for step in steps.keys() {
            let kept = wanted
                .get(identity.as_str())
                .is_some_and(|wanted| wanted.contains_key(step));
            if !kept {
                transaction
                    .execute(
                        "DELETE FROM history_steps WHERE identity = ?1 AND step = ?2",
                        params![identity, *step as i64],
                    )
                    .map_err(failed)?;
            }
        }
    }
    for ((identity, id), (is_redo, position), step) in history_rows(snapshot) {
        match known.get(identity.as_str()).and_then(|steps| steps.get(&id)) {
            None => insert_history_step(transaction, identity, step, is_redo, position)?,
            Some(&place) if place == (is_redo, position) => {}
            Some(_) => {
                transaction
                    .execute(
                        "UPDATE history_steps SET stack = ?3, position = ?4
                         WHERE identity = ?1 AND step = ?2",
                        params![
                            identity,
                            id as i64,
                            history_stack_name(is_redo),
                            position as i64
                        ],
                    )
                    .map_err(failed)?;
            }
        }
    }
    Ok(())
}

/// Every step in `snapshot`, as `((identity, id), (is redo, position), step)`.
pub(super) fn history_rows(
    snapshot: &CampaignProjectSnapshot,
) -> impl Iterator<Item = ((&String, u64), (bool, usize), &HistoryStep)> {
    snapshot.history.iter().flat_map(|(identity, entry)| {
        [(false, &entry.undo), (true, &entry.redo)]
            .into_iter()
            .flat_map(move |(is_redo, steps)| {
                steps
                    .iter()
                    .enumerate()
                    .map(move |(position, step)| ((identity, step.id), (is_redo, position), step))
            })
    })
}

/// Where each step of `snapshot` sits, by `(identity, id)`: what
/// [`SavedProjectState::history_rows`] records once it is written.
pub(super) fn history_row_map(snapshot: &CampaignProjectSnapshot) -> HistoryRows {
    let mut rows = HistoryRows::new();
    for ((identity, id), place, _) in history_rows(snapshot) {
        // The identity is copied once, for its first step.
        match rows.get_mut(identity.as_str()) {
            Some(steps) => {
                steps.insert(id, place);
            }
            None => {
                rows.insert(identity.clone(), HashMap::from([(id, place)]));
            }
        }
    }
    rows
}

pub(super) fn history_stack_name(is_redo: bool) -> &'static str {
    if is_redo { "redo" } else { "undo" }
}

pub(super) fn insert_history_step(
    transaction: &rusqlite::Transaction<'_>,
    identity: &str,
    step: &HistoryStep,
    is_redo: bool,
    position: usize,
) -> Result<(), String> {
    transaction
        .execute(
            "INSERT OR REPLACE INTO history_steps
             (identity, step, stack, position, label, bytes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                identity,
                step.id as i64,
                history_stack_name(is_redo),
                position as i64,
                step.label,
                step.bytes.as_slice(),
            ],
        )
        .map_err(|error| format!("Could not write project history for {identity}: {error}"))?;
    Ok(())
}

/// Write the project to `path`.
///
/// `on_disk` is what the last successful save left in the overlays table, by
/// identity and digest; overlay rows whose bytes are unchanged are then left
/// alone. Rewriting every overlay meant editing a 4 MiB scenario also rewrote
/// the 105 MiB animation graph stashed beside it. Pass `None` when the file's
/// contents are unknown — every overlay is replaced, as before.
pub(in crate::app) fn save_campaign_project(
    path: &Path,
    snapshot: &CampaignProjectSnapshot,
    on_disk: Option<&SavedProjectState>,
    scope: ProjectScope,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create project folder: {error}"))?;
    }
    let mut connection = Connection::open(path)
        .map_err(|error| format!("Could not open project {}: {error}", path.display()))?;
    connection
        .execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS project (
                 id INTEGER PRIMARY KEY CHECK (id = 1),
                 version INTEGER NOT NULL,
                 game TEXT NOT NULL,
                 source_path TEXT NOT NULL,
                 selected_identity TEXT
             );
             CREATE TABLE IF NOT EXISTS tabs (
                 position INTEGER PRIMARY KEY,
                 identity TEXT NOT NULL UNIQUE,
                 label TEXT NOT NULL,
                 group_tag INTEGER NOT NULL,
                 logical_path TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 package TEXT,
                 floating INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS overlays (
                 identity TEXT PRIMARY KEY,
                 group_tag INTEGER NOT NULL,
                 logical_path TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 package TEXT,
                 bytes BLOB NOT NULL
             );
             CREATE TABLE IF NOT EXISTS history (
                 identity TEXT NOT NULL,
                 stack TEXT NOT NULL,
                 position INTEGER NOT NULL,
                 label TEXT NOT NULL,
                 bytes BLOB NOT NULL,
                 PRIMARY KEY (identity, stack, position)
             );
             -- Keyed by step rather than position, so a stack shifting by
             -- one updates positions instead of rewriting every step's bytes.
             -- Replaces `history`, which older builds wrote and which is still
             -- read, and cleared by the first save that finds rows in it.
             CREATE TABLE IF NOT EXISTS history_steps (
                 identity TEXT NOT NULL,
                 step INTEGER NOT NULL,
                 stack TEXT NOT NULL,
                 position INTEGER NOT NULL,
                 label TEXT NOT NULL,
                 bytes BLOB NOT NULL,
                 PRIMARY KEY (identity, step)
             );
             CREATE TABLE IF NOT EXISTS folders (
                 path TEXT PRIMARY KEY
             );
             -- What a Save As copy was copied from, by the copy's identity.
             -- A table of its own so older builds, which ignore it, still
             -- read the project.
             CREATE TABLE IF NOT EXISTS overlay_origins (
                 identity TEXT PRIMARY KEY,
                 copied_from TEXT NOT NULL
             );",
        )
        .map_err(|error| format!("Could not initialize project database: {error}"))?;
    let transaction = connection
        .transaction()
        .map_err(|error| format!("Could not start project transaction: {error}"))?;
    transaction
        .execute("DELETE FROM project", [])
        .and_then(|_| transaction.execute("DELETE FROM tabs", []))
        .map_err(|error| format!("Could not reset project database: {error}"))?;
    // Overlays are reconciled rather than replaced: drop the ones that are gone,
    // rewrite only the ones whose bytes differ.
    match on_disk {
        Some(on_disk) => {
            for identity in on_disk.overlays.keys() {
                if !snapshot.overlays.contains_key(identity) {
                    transaction
                        .execute(
                            "DELETE FROM overlays WHERE identity = ?1",
                            params![identity],
                        )
                        .map_err(|error| {
                            format!("Could not drop project tag {identity}: {error}")
                        })?;
                }
            }
        }
        None => {
            transaction
                .execute("DELETE FROM overlays", [])
                .map_err(|error| format!("Could not reset project overlays: {error}"))?;
        }
    }
    // A sidecar travels to whoever installs the mod. The author's install path
    // (which often names their account), open tabs and selection are their
    // session, not the mod's. Opening a project whose source path finds no
    // Paks folder falls back to the configured install, then a picker.
    let sidecar = scope == ProjectScope::ModSidecar;
    let source_path = if sidecar {
        String::new()
    } else {
        snapshot.source_path.to_string_lossy().into_owned()
    };
    let selected_identity = if sidecar { None } else { snapshot.selected_identity.as_deref() };
    let tabs: &[CampaignProjectTab] = if sidecar { &[] } else { &snapshot.tabs };
    transaction
        .execute(
            "INSERT INTO project (id, version, game, source_path, selected_identity)
             VALUES (1, ?1, ?2, ?3, ?4)",
            params![
                CAMPAIGN_PROJECT_VERSION,
                snapshot.game.as_str(),
                source_path,
                selected_identity,
            ],
        )
        .map_err(|error| format!("Could not write project metadata: {error}"))?;
    for (position, tab) in tabs.iter().enumerate() {
        transaction
            .execute(
                "INSERT INTO tabs
                 (position, identity, label, group_tag, logical_path, kind, package, floating)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    position as i64,
                    tab.identity,
                    tab.label,
                    i64::from(tab.group_tag),
                    tab.logical_path,
                    tab.kind.as_str(),
                    tab.package,
                    tab.floating as i64,
                ],
            )
            .map_err(|error| format!("Could not write project tab {}: {error}", tab.label))?;
    }
    for overlay in snapshot.overlays.values() {
        if on_disk
            .is_some_and(|on_disk| on_disk.overlays.get(&overlay.identity) == Some(&overlay.digest))
        {
            continue;
        }
        transaction
            .execute(
                "INSERT OR REPLACE INTO overlays
                 (identity, group_tag, logical_path, kind, package, bytes)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    overlay.identity,
                    i64::from(overlay.group_tag),
                    overlay.logical_path,
                    overlay.kind.as_str(),
                    overlay.package,
                    overlay.bytes.as_slice(),
                ],
            )
            .map_err(|error| {
                format!(
                    "Could not write project tag {}: {error}",
                    overlay.logical_path
                )
            })?;
    }
    // History is reconciled by step id. A step's bytes never change once it
    // exists, so only steps new since the last save are written; the rest are
    // moved (an undo stack shifts by one on every edit) or dropped. Keyed by
    // position, every save used to rewrite every step, each a whole tag.
    // Skipped entirely when nothing has changed.
    let history_unchanged =
        on_disk.is_some_and(|on_disk| on_disk.history == snapshot.history_digest());
    if !history_unchanged {
        write_history(&transaction, snapshot, on_disk, scope)?;
    }
    // Replaced wholesale, like folders: a row per copy, and few of those.
    transaction
        .execute("DELETE FROM overlay_origins", [])
        .map_err(|error| format!("Could not reset project tag origins: {error}"))?;
    for overlay in snapshot.overlays.values() {
        if let Some(source) = &overlay.copied_from {
            transaction
                .execute(
                    "INSERT INTO overlay_origins (identity, copied_from) VALUES (?1, ?2)",
                    params![overlay.identity, source],
                )
                .map_err(|error| {
                    format!("Could not write project tag origin {}: {error}", overlay.logical_path)
                })?;
        }
    }
    // Folders are replaced wholesale: the set is a handful of short strings, so
    // reconciling it would cost more than rewriting it. Session scope only —
    // like history, a folder is the author's own organisation, and the sidecar
    // travels to whoever installs the mod.
    transaction
        .execute("DELETE FROM folders", [])
        .map_err(|error| format!("Could not reset project folders: {error}"))?;
    if scope == ProjectScope::Session {
        for folder in &snapshot.folders {
            transaction
                .execute("INSERT INTO folders (path) VALUES (?1)", params![folder])
                .map_err(|error| format!("Could not write project folder {folder}: {error}"))?;
        }
    }
    transaction
        .commit()
        .map_err(|error| format!("Could not commit project database: {error}"))
}

/// Each Save As copy's source identity, by the copy's identity; empty for a
/// project written before the table existed.
pub(super) fn read_overlay_origins(connection: &Connection) -> Result<Vec<(String, String)>, String> {
    if !table_exists(connection, "overlay_origins")? {
        return Ok(Vec::new());
    }
    let mut statement = connection
        .prepare("SELECT identity, copied_from FROM overlay_origins")
        .map_err(|error| format!("Could not read project copy origins: {error}"))?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .map_err(|error| format!("Could not query project copy origins: {error}"))?;
    rows.map(|row| row.map_err(|error| format!("Could not decode a project copy origin: {error}")))
        .collect()
}

/// Whether the project database has a table called `name`.
///
/// The optional tables are read only when present, and absence is the one
/// failure that means "an older project". Anything else -- a damaged or locked
/// table -- is an error: read as empty, a copy would lose its origin and the
/// next save would write the loss back.
pub(super) fn table_exists(connection: &Connection, name: &str) -> Result<bool, String> {
    connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![name],
            |row| row.get::<_, i64>(0),
        )
        .map(|count| count > 0)
        .map_err(|error| format!("Could not read the project's table list: {error}"))
}

/// Read the pending-folder set, tolerating a project written before the table
/// existed.
///
/// An added table needs no `CAMPAIGN_PROJECT_VERSION` bump: an older build
/// ignores tables it does not know, and the reader accepts every version it
/// lists, so the table being absent is all an older project looks like.
pub(super) fn read_project_folders(connection: &Connection) -> Result<std::collections::BTreeSet<String>, String> {
    if !table_exists(connection, "folders")? {
        return Ok(Default::default());
    }
    let mut statement = connection
        .prepare("SELECT path FROM folders")
        .map_err(|error| format!("Could not read project folders: {error}"))?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|error| format!("Could not query project folders: {error}"))?;
    let mut folders = std::collections::BTreeSet::new();
    for row in rows {
        let path = row.map_err(|error| format!("Could not decode a project folder: {error}"))?;
        if !path.trim().is_empty() {
            folders.insert(path);
        }
    }
    Ok(folders)
}

/// A version 1 project's tag paths, rewritten from `/` to `\`: identities,
/// logical paths and folders. A package is an Unreal path, and keeps its `/`.
pub(super) fn upgrade_v1_tag_paths(snapshot: &mut CampaignProjectSnapshot) {
    let upgrade = |path: &mut String| *path = path.replace('/', "\\");
    if let Some(selected) = snapshot.selected_identity.as_mut() {
        upgrade(selected);
    }
    for tab in &mut snapshot.tabs {
        upgrade(&mut tab.identity);
        upgrade(&mut tab.logical_path);
    }
    snapshot.overlays = std::mem::take(&mut snapshot.overlays)
        .into_values()
        .map(|mut overlay| {
            upgrade(&mut overlay.identity);
            upgrade(&mut overlay.logical_path);
            if let Some(source) = overlay.copied_from.as_mut() {
                upgrade(source);
            }
            (overlay.identity.clone(), overlay)
        })
        .collect();
    snapshot.history = std::mem::take(&mut snapshot.history)
        .into_iter()
        .map(|(identity, history)| (identity.replace('/', "\\"), history))
        .collect();
    snapshot.folders = std::mem::take(&mut snapshot.folders)
        .into_iter()
        .map(|folder| folder.replace('/', "\\"))
        .collect();
}

pub(in crate::app) fn load_campaign_project(path: &Path) -> Result<CampaignProjectSnapshot, String> {
    load_campaign_project_upgrading(path).map(|(snapshot, _)| snapshot)
}

/// [`load_campaign_project`], and whether the file was an older version upgraded
/// in memory. Opening a project never writes to it; an upgraded one still holds
/// the old spelling on disk, so nothing in it may be taken as already saved.
pub(in crate::app) fn load_campaign_project_upgrading(
    path: &Path,
) -> Result<(CampaignProjectSnapshot, bool), String> {
    let connection = Connection::open(path)
        .map_err(|error| format!("Could not open project {}: {error}", path.display()))?;
    let (version, game, source_path, selected_identity): (i64, String, String, Option<String>) =
        connection
            .query_row(
                "SELECT version, game, source_path, selected_identity FROM project WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .map_err(|error| format!("Could not read project metadata: {error}"))?;
    if version != 1 && version != CAMPAIGN_PROJECT_VERSION {
        return Err(format!(
            "Unsupported Baboon project version {version} (expected {CAMPAIGN_PROJECT_VERSION})"
        ));
    }
    if game != GameId::CampaignEvolved.as_str() {
        return Err(format!("Project is for unsupported game '{game}'"));
    }
    let game = GameId::CampaignEvolved;

    let mut tabs_statement = connection
        .prepare(
            "SELECT identity, label, group_tag, logical_path, kind, package, floating
             FROM tabs ORDER BY position",
        )
        .map_err(|error| format!("Could not read project tabs: {error}"))?;
    let tabs = tabs_statement
        .query_map([], |row| {
            let kind: String = row.get(4)?;
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                kind,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, i64>(6)? != 0,
            ))
        })
        .map_err(|error| format!("Could not query project tabs: {error}"))?
        .map(|row| {
            let (identity, label, group_tag, logical_path, kind, package, floating) =
                row.map_err(|error| format!("Could not decode project tab: {error}"))?;
            let kind = CampaignProjectTagKind::from_str(&kind)
                .ok_or_else(|| format!("Unknown project tag kind '{kind}'"))?;
            Ok(CampaignProjectTab {
                group_tag: stored_group_tag(group_tag, &identity)?,
                identity,
                label,
                logical_path,
                kind,
                package,
                floating,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    drop(tabs_statement);

    let mut overlays_statement = connection
        .prepare("SELECT identity, group_tag, logical_path, kind, package, bytes FROM overlays")
        .map_err(|error| format!("Could not read project tags: {error}"))?;
    let overlays = overlays_statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Vec<u8>>(5)?,
            ))
        })
        .map_err(|error| format!("Could not query project tags: {error}"))?
        .map(|row| {
            let (identity, group_tag, logical_path, kind, package, bytes) =
                row.map_err(|error| format!("Could not decode project tag: {error}"))?;
            let kind = CampaignProjectTagKind::from_str(&kind)
                .ok_or_else(|| format!("Unknown project tag kind '{kind}'"))?;
            let group_tag = stored_group_tag(group_tag, &identity)?;
            Ok((
                identity.clone(),
                CampaignProjectOverlay {
                    identity,
                    group_tag,
                    logical_path,
                    kind,
                    package,
                    digest: overlay_digest(&bytes),
                    bytes: Arc::new(bytes),
                    copied_from: None,
                },
            ))
        })
        .collect::<Result<HashMap<_, _>, String>>()?;
    let mut overlays = overlays;
    for (identity, source) in read_overlay_origins(&connection)? {
        if let Some(overlay) = overlays.get_mut(&identity) {
            overlay.copied_from = Some(source);
        }
    }

    // A project written before history existed simply has no table. That is a
    // session with nothing to undo, not a project that fails to open. One
    // written before steps had ids keeps them in `history`, by position; its
    // steps are given fresh ids, and its next save moves them across.
    let mut history = read_history(
        &connection,
        "history_steps",
        "SELECT identity, stack, label, bytes, step FROM history_steps
         ORDER BY identity, stack, position",
    )?;
    if history.is_empty() {
        history = read_history(
            &connection,
            "history",
            "SELECT identity, stack, label, bytes, NULL FROM history
             ORDER BY identity, stack, position",
        )?;
    }

    let folders = read_project_folders(&connection)?;
    let mut snapshot = CampaignProjectSnapshot {
        game,
        source_path: PathBuf::from(source_path),
        selected_identity,
        tabs,
        overlays,
        history,
        folders,
    };
    let upgraded = version == 1;
    if upgraded {
        upgrade_v1_tag_paths(&mut snapshot);
    }
    Ok((snapshot, upgraded))
}

/// A group tag as the project stores it. The writer only ever stores a `u32`
/// widened to `i64`, so anything else is a damaged or hand-edited file, refused
/// rather than wrapped into some other group.
pub(super) fn stored_group_tag(value: i64, identity: &str) -> Result<u32, String> {
    u32::try_from(value).map_err(|_| format!("Project tag {identity} has an invalid group tag {value}"))
}

/// Read history rows as `(identity, stack, label, bytes, step id or NULL)`.
/// A missing table reads as no history.
pub(super) fn read_history(
    connection: &Connection,
    table: &str,
    query: &str,
) -> Result<BTreeMap<String, TagHistory>, String> {
    let mut history: BTreeMap<String, TagHistory> = BTreeMap::new();
    if !table_exists(connection, table)? {
        return Ok(history);
    }
    let mut statement = connection
        .prepare(query)
        .map_err(|error| format!("Could not read project history: {error}"))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Vec<u8>>(3)?,
                row.get::<_, Option<i64>>(4)?,
            ))
        })
        .map_err(|error| format!("Could not query project history: {error}"))?;
    for row in rows {
        let (identity, stack, label, bytes, id) =
            row.map_err(|error| format!("Could not decode project history: {error}"))?;
        let bytes = Arc::new(bytes);
        let snapshot = match id {
            Some(id) => {
                let id = u64::try_from(id)
                    .map_err(|_| format!("Project history for {identity} has an invalid step id {id}"))?;
                crate::app::Snapshot::restored(id, bytes, label)
            }
            None => crate::app::Snapshot::restored(crate::app::next_snapshot_id(), bytes, label),
        };
        let step = HistoryStep {
            id: snapshot.id,
            label: snapshot.label,
            bytes: snapshot.bytes,
        };
        let entry = history.entry(identity).or_default();
        match stack.as_str() {
            "undo" => entry.undo.push(step),
            "redo" => entry.redo.push(step),
            // A stack name this build does not know is skipped rather than
            // guessed at: restoring a step onto the wrong stack would undo
            // in the wrong direction.
            _ => {}
        }
    }
    Ok(history)
}
