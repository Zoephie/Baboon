//! Lazy, read-only access to the generated Halo Script documentation database.

use super::*;
use rusqlite::{Connection, OptionalExtension, params};

use crate::core::bundled::SCRIPT_DOCS_FILE;

/// The games with HaloScript documentation, in the order the help lists them.
pub(in crate::app) fn script_doc_games() -> impl Iterator<Item = GameId> {
    GameId::ALL.into_iter().filter(|game| game.has_script_docs())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) enum ScriptDocCategory {
    Functions,
    Globals,
    Types,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) enum ScriptDocNetworkFilter {
    All,
    Yes,
    Unknown,
    No,
}

impl ScriptDocNetworkFilter {
    fn query_value(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Yes => "yes",
            Self::Unknown => "unknown",
            Self::No => "no",
        }
    }
}

#[derive(Clone)]
pub(in crate::app) struct ScriptDocRow {
    pub(in crate::app) key: String,
    pub(in crate::app) name: String,
    pub(in crate::app) kind: String,
    pub(in crate::app) summary: String,
}

pub(in crate::app) enum ScriptDocDetail {
    Function {
        name: String,
        overloads: Vec<FunctionOverload>,
        examples: Vec<ScriptExample>,
    },
    Global {
        name: String,
        value_type: String,
        signature: String,
        description: String,
    },
    Type {
        name: String,
        /// The first [`TYPE_USAGE_LIMIT`] usages, by role and then name.
        usages: Vec<TypeUsage>,
        /// Every documented usage, so the pane can say when it shows fewer.
        total: i64,
    },
}

pub(in crate::app) struct FunctionOverload {
    pub(in crate::app) return_type: String,
    pub(in crate::app) signature: String,
    pub(in crate::app) description: String,
    pub(in crate::app) network_safe: Option<String>,
}

pub(in crate::app) struct ScriptExample {
    pub(in crate::app) source_file: String,
    pub(in crate::app) source_line: i64,
    pub(in crate::app) code: String,
}

pub(in crate::app) struct TypeUsage {
    pub(in crate::app) role: String,
    pub(in crate::app) symbol_name: String,
    pub(in crate::app) signature: String,
}

pub(in crate::app) struct ScriptDocsUiState {
    database: LazyDatabase,
    pub(in crate::app) game: GameId,
    pub(in crate::app) category: ScriptDocCategory,
    pub(in crate::app) network_filter: ScriptDocNetworkFilter,
    pub(in crate::app) search: String,
    pub(in crate::app) selected: Option<String>,
    pub(in crate::app) rows: Vec<ScriptDocRow>,
    pub(in crate::app) detail: Option<ScriptDocDetail>,
    last_query: Option<(GameId, ScriptDocCategory, ScriptDocNetworkFilter, String)>,
}

impl Default for ScriptDocsUiState {
    fn default() -> Self {
        Self {
            database: LazyDatabase::Unloaded,
            game: GameId::HaloCe,
            category: ScriptDocCategory::Functions,
            network_filter: ScriptDocNetworkFilter::All,
            search: String::new(),
            selected: None,
            rows: Vec::new(),
            detail: None,
            last_query: None,
        }
    }
}

impl ScriptDocsUiState {
    pub(in crate::app) fn error(&self) -> Option<&str> {
        self.database.error()
    }

    pub(in crate::app) fn ensure_loaded(&mut self, docs_root: &Path) {
        if !matches!(self.database, LazyDatabase::Unloaded) {
            return;
        }
        let path = docs_root.join(SCRIPT_DOCS_FILE);
        self.database = match open_database(&path) {
            Ok(connection) => LazyDatabase::Loaded(connection),
            Err(error) => LazyDatabase::Failed(error),
        };
    }

    pub(in crate::app) fn refresh(&mut self) {
        // Compared in place: this runs every frame the tab is drawn, and the
        // query only needs copying when it has changed.
        if self.last_query.as_ref().is_some_and(|(game, category, network_filter, search)| {
            *game == self.game
                && *category == self.category
                && *network_filter == self.network_filter
                && *search == self.search
        }) {
            return;
        }
        let query = (
            self.game,
            self.category,
            self.network_filter,
            self.search.clone(),
        );
        let LazyDatabase::Loaded(connection) = &self.database else {
            return;
        };
        match query_rows(
            connection,
            self.game.as_str(),
            self.category,
            self.network_filter,
            &self.search,
        ) {
            Ok(rows) => {
                self.rows = rows;
                // A key is a bare name, so in another game or category the
                // same key is a different symbol and its detail is stale. A
                // new search or filter keeps the selection while it is listed.
                let same_symbols = self.last_query.as_ref().is_some_and(|(game, category, ..)| {
                    *game == query.0 && *category == query.1
                });
                self.last_query = Some(query);
                if !same_symbols
                    || self
                        .selected
                        .as_ref()
                        .is_some_and(|selected| self.rows.iter().all(|row| &row.key != selected))
                {
                    self.selected = None;
                    self.detail = None;
                }
            }
            Err(error) => self.database = LazyDatabase::Failed(error),
        }
    }

    pub(in crate::app) fn select(&mut self, key: String) {
        if self.selected.as_ref() == Some(&key) {
            return;
        }
        let LazyDatabase::Loaded(connection) = &self.database else {
            return;
        };
        match query_detail(connection, self.game.as_str(), self.category, &key) {
            Ok(detail) => {
                self.selected = Some(key);
                self.detail = detail;
            }
            Err(error) => self.database = LazyDatabase::Failed(error),
        }
    }
}

/// The most usages a type's detail lists. The commonest types (`boolean`,
/// `void`) have a couple of thousand, more than a pane can usefully show.
pub(in crate::app) const TYPE_USAGE_LIMIT: i64 = 500;

fn open_database(path: &Path) -> Result<Connection, String> {
    crate::core::bundled::open_script_docs(path)
}

fn query_rows(
    connection: &Connection,
    game: &str,
    category: ScriptDocCategory,
    network_filter: ScriptDocNetworkFilter,
    search: &str,
) -> Result<Vec<ScriptDocRow>, String> {
    let needle = search.trim().to_ascii_lowercase();
    let literal = super::escape_like(&needle);
    let contains = format!("%{literal}%");
    let prefix = format!("{literal}%");
    let sql = match category {
        ScriptDocCategory::Functions => {
            "SELECT name, MIN(return_type),
                    COALESCE(NULLIF(MAX(description),''),'No description supplied.'),
                    CASE WHEN lower(name)=?2 THEN 0 WHEN lower(name) LIKE ?3 ESCAPE '\\' THEN 1 ELSE 2 END rank
             FROM functions f
             WHERE game_id=?1 AND (?2='' OR lower(name) LIKE ?4 ESCAPE '\\' OR lower(signature) LIKE ?4 ESCAPE '\\'
                 OR lower(description) LIKE ?4 ESCAPE '\\' OR EXISTS(SELECT 1 FROM examples e WHERE e.game_id=f.game_id AND e.function_name=f.name AND lower(e.code) LIKE ?4 ESCAPE '\\'))
               AND (?5='all'
                    OR (?5='yes' AND lower(trim(COALESCE(network_safe,''))) LIKE 'yes%')
                    OR (?5='no' AND lower(trim(COALESCE(network_safe,''))) LIKE 'no%')
                    OR (?5='unknown' AND lower(trim(COALESCE(network_safe,''))) NOT LIKE 'yes%'
                                      AND lower(trim(COALESCE(network_safe,''))) NOT LIKE 'no%'))
             GROUP BY name ORDER BY rank,name COLLATE NOCASE"
        }
        ScriptDocCategory::Globals => {
            "SELECT name,value_type,COALESCE(NULLIF(description,''),signature),
                    CASE WHEN lower(name)=?2 THEN 0 WHEN lower(name) LIKE ?3 ESCAPE '\\' THEN 1 ELSE 2 END rank
             FROM globals WHERE game_id=?1 AND ?5=?5 AND (?2='' OR lower(name) LIKE ?4 ESCAPE '\\' OR lower(signature) LIKE ?4 ESCAPE '\\' OR lower(description) LIKE ?4 ESCAPE '\\')
             ORDER BY rank,name COLLATE NOCASE"
        }
        ScriptDocCategory::Types => {
            // The count is every usage of the type, taken apart from the
            // search: a type found through one usage still has all of them.
            "SELECT name,total,printf('%d documented usages',total),rank FROM (
                 SELECT t.name name,
                        (SELECT COUNT(*) FROM type_usages c WHERE c.game_id=t.game_id AND c.type_name=t.name) total,
                        CASE WHEN lower(t.name)=?2 THEN 0 WHEN lower(t.name) LIKE ?3 ESCAPE '\\' THEN 1 ELSE 2 END rank
                 FROM types t
                 WHERE t.game_id=?1 AND ?5=?5 AND (?2='' OR lower(t.name) LIKE ?4 ESCAPE '\\'
                     OR EXISTS(SELECT 1 FROM type_usages u WHERE u.game_id=t.game_id AND u.type_name=t.name
                         AND (lower(u.symbol_name) LIKE ?4 ESCAPE '\\' OR lower(u.signature) LIKE ?4 ESCAPE '\\'))))
             ORDER BY rank,name COLLATE NOCASE"
        }
    };
    let mut statement = connection.prepare(sql).map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(
            params![game, needle, prefix, contains, network_filter.query_value()],
            |row| {
                let name: String = row.get(0)?;
                Ok(ScriptDocRow {
                    key: name.clone(),
                    name,
                    kind: match category {
                        ScriptDocCategory::Types => {
                            let count: i64 = row.get(1)?;
                            format!("{count} uses")
                        }
                        _ => row.get(1)?,
                    },
                    summary: row.get(2)?,
                })
            },
        )
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    Ok(rows)
}

fn query_detail(
    connection: &Connection,
    game: &str,
    category: ScriptDocCategory,
    key: &str,
) -> Result<Option<ScriptDocDetail>, String> {
    match category {
        ScriptDocCategory::Functions => {
            let mut statement = connection
                .prepare(
                    "SELECT return_type,signature,description,network_safe FROM functions \
                     WHERE game_id=?1 AND name=?2 ORDER BY source_order",
                )
                .map_err(|error| error.to_string())?;
            let overloads = statement
                .query_map(params![game, key], |row| {
                    Ok(FunctionOverload {
                        return_type: row.get(0)?,
                        signature: row.get(1)?,
                        description: row.get(2)?,
                        network_safe: row.get(3)?,
                    })
                })
                .map_err(|error| error.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?;
            if overloads.is_empty() {
                return Ok(None);
            }
            let mut statement = connection
                .prepare(
                    "SELECT source_file,source_line,code FROM examples \
                     WHERE game_id=?1 AND function_name=?2 ORDER BY source_file,source_line LIMIT 3",
                )
                .map_err(|error| error.to_string())?;
            let examples = statement
                .query_map(params![game, key], |row| {
                    Ok(ScriptExample {
                        source_file: row.get(0)?,
                        source_line: row.get(1)?,
                        code: row.get(2)?,
                    })
                })
                .map_err(|error| error.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?;
            Ok(Some(ScriptDocDetail::Function { name: key.to_owned(), overloads, examples }))
        }
        ScriptDocCategory::Globals => connection
            .query_row(
                "SELECT name,value_type,signature,description FROM globals \
                 WHERE game_id=?1 AND name=?2",
                params![game, key],
                |row| {
                    Ok(ScriptDocDetail::Global {
                        name: row.get(0)?,
                        value_type: row.get(1)?,
                        signature: row.get(2)?,
                        description: row.get(3)?,
                    })
                },
            )
            .optional()
            .map_err(|error| error.to_string()),
        ScriptDocCategory::Types => {
            let mut statement = connection
                .prepare(
                    "SELECT role,symbol_name,signature FROM type_usages \
                     WHERE game_id=?1 AND type_name=?2 ORDER BY role,symbol_name COLLATE NOCASE LIMIT ?3",
                )
                .map_err(|error| error.to_string())?;
            let usages = statement
                .query_map(params![game, key, TYPE_USAGE_LIMIT], |row| {
                    Ok(TypeUsage {
                        role: row.get(0)?,
                        symbol_name: row.get(1)?,
                        signature: row.get(2)?,
                    })
                })
                .map_err(|error| error.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?;
            let total = connection
                .query_row(
                    "SELECT COUNT(*) FROM type_usages WHERE game_id=?1 AND type_name=?2",
                    params![game, key],
                    |row| row.get(0),
                )
                .map_err(|error| error.to_string())?;
            Ok(Some(ScriptDocDetail::Type { name: key.to_owned(), usages, total }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database_path() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/script_docs.sqlite3")
    }

    #[test]
    fn opens_database_read_only_and_rejects_missing_database() {
        assert!(open_database(&database_path()).is_ok());
        let missing = crate::core::test_kits::unique_temp_path("missing-script-docs");
        assert!(open_database(&missing).is_err());
    }

    #[test]
    fn function_search_prioritizes_exact_and_prefix_names() {
        let connection = open_database(&database_path()).unwrap();
        let rows = query_rows(
            &connection,
            "halo3_mcc",
            ScriptDocCategory::Functions,
            ScriptDocNetworkFilter::All,
            "sleep",
        )
        .unwrap();
        assert!(!rows.is_empty());
        assert_eq!(rows[0].name, "sleep");
    }

    #[test]
    fn every_category_returns_rows_and_details() {
        let connection = open_database(&database_path()).unwrap();
        for category in [
            ScriptDocCategory::Functions,
            ScriptDocCategory::Globals,
            ScriptDocCategory::Types,
        ] {
            let rows = query_rows(
                &connection,
                "haloce_mcc",
                category,
                ScriptDocNetworkFilter::All,
                "",
            )
            .unwrap();
            assert!(!rows.is_empty());
            assert!(
                query_detail(&connection, "haloce_mcc", category, &rows[0].key)
                    .unwrap()
                    .is_some()
            );
        }
    }

    #[test]
    fn network_safety_filter_separates_yes_unknown_and_no() {
        let connection = open_database(&database_path()).unwrap();
        for filter in [
            ScriptDocNetworkFilter::Yes,
            ScriptDocNetworkFilter::Unknown,
            ScriptDocNetworkFilter::No,
        ] {
            let rows = query_rows(
                &connection,
                "halo3_mcc",
                ScriptDocCategory::Functions,
                filter,
                "",
            )
            .unwrap();
            assert!(!rows.is_empty(), "{filter:?} returned no functions");
        }
    }

    #[test]
    fn corrupt_or_unsupported_schema_is_reported() {
        let path = crate::core::test_kits::unique_temp_path("invalid-script-docs");
        {
            let connection = Connection::open(&path).unwrap();
            connection
                .execute_batch(
                    "CREATE TABLE metadata(key TEXT PRIMARY KEY,value TEXT NOT NULL);
                 INSERT INTO metadata VALUES('schema_version','999');",
                )
                .unwrap();
        }
        let error = open_database(&path).err().unwrap();
        assert!(error.contains("Unsupported script documentation schema"));
        let _ = std::fs::remove_file(path);
    }

    /// A database with just the tables the search reads, holding `rows` of
    /// SQL to insert.
    fn small_database(rows: &str) -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(&format!(
                "CREATE TABLE functions(game_id TEXT,name TEXT,return_type TEXT,signature TEXT,
                     description TEXT,network_safe TEXT,source_order INTEGER);
                 CREATE TABLE examples(game_id TEXT,function_name TEXT,source_file TEXT,
                     source_line INTEGER,code TEXT);
                 CREATE TABLE types(game_id TEXT,name TEXT);
                 CREATE TABLE type_usages(game_id TEXT,type_name TEXT,role TEXT,
                     symbol_name TEXT,signature TEXT);
                 {rows}"
            ))
            .unwrap();
        connection
    }

    #[test]
    fn an_underscore_in_the_search_matches_only_an_underscore() {
        let connection = small_database(
            "INSERT INTO functions VALUES('g','ai_place','void','(ai_place <ai>)','',NULL,0);
             INSERT INTO functions VALUES('g','aiXplace','void','(aiXplace <ai>)','',NULL,1);",
        );
        let rows = query_rows(
            &connection,
            "g",
            ScriptDocCategory::Functions,
            ScriptDocNetworkFilter::All,
            "ai_place",
        )
        .unwrap();
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["ai_place"]);
    }

    #[test]
    fn a_type_found_through_one_usage_still_counts_all_of_them() {
        let connection = small_database(
            "INSERT INTO types VALUES('g','boolean');
             INSERT INTO type_usages VALUES('g','boolean','returns','unit_kill','(unit_kill <unit>)');
             INSERT INTO type_usages VALUES('g','boolean','returns','ai_allegiance','(ai_allegiance)');
             INSERT INTO type_usages VALUES('g','boolean','argument','print','(print <boolean>)');",
        );
        let rows = query_rows(
            &connection,
            "g",
            ScriptDocCategory::Types,
            ScriptDocNetworkFilter::All,
            "unit_",
        )
        .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, "3 uses");
        assert_eq!(rows[0].summary, "3 documented usages");
        let Some(ScriptDocDetail::Type { usages, total, .. }) =
            query_detail(&connection, "g", ScriptDocCategory::Types, "boolean").unwrap()
        else {
            panic!("boolean has a type detail");
        };
        assert_eq!((usages.len(), total), (3, 3));
    }

    #[test]
    fn a_type_detail_reports_every_usage_past_the_ones_it_lists() {
        let connection = open_database(&database_path()).unwrap();
        let Some(ScriptDocDetail::Type { usages, total, .. }) =
            query_detail(&connection, "halo4_mcc", ScriptDocCategory::Types, "boolean").unwrap()
        else {
            panic!("halo4_mcc documents boolean");
        };
        assert_eq!(usages.len() as i64, TYPE_USAGE_LIMIT);
        assert!(total > TYPE_USAGE_LIMIT, "{total}");
    }

    fn loaded_state() -> ScriptDocsUiState {
        let mut state = ScriptDocsUiState::default();
        state.ensure_loaded(&Path::new(env!("CARGO_MANIFEST_DIR")).join("docs"));
        assert!(state.error().is_none(), "{:?}", state.error());
        state.game = GameId::Halo3;
        state.refresh();
        state.select("sleep".to_owned());
        assert_eq!(state.selected.as_deref(), Some("sleep"));
        state
    }

    #[test]
    fn a_new_search_keeps_the_selection_while_it_is_still_listed() {
        let mut state = loaded_state();
        "sle".clone_into(&mut state.search);
        state.refresh();
        assert_eq!(state.selected.as_deref(), Some("sleep"));
        assert!(state.detail.is_some(), "the detail pane stays filled");
        "no_function_is_called_this".clone_into(&mut state.search);
        state.refresh();
        assert!(state.selected.is_none() && state.detail.is_none());
    }

    #[test]
    fn another_game_drops_the_selection_even_when_the_name_is_listed_there_too() {
        let mut state = loaded_state();
        state.game = GameId::HaloReach;
        state.refresh();
        assert!(state.rows.iter().any(|row| row.key == "sleep"));
        assert!(state.selected.is_none() && state.detail.is_none());
    }
}
