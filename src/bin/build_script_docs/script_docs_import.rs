//! Deterministic importer for Halo Script reference documents and examples.

use crate::sqlite_artifact::write_sqlite_artifact;
use rusqlite::{Connection, Transaction, params};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::artifacts::SCRIPT_DOCS_SCHEMA_VERSION as SCHEMA_VERSION;

const GAMES: [(&str, &str, &str); 7] = [
    ("h1", "haloce_mcc", "Halo: Combat Evolved"),
    ("h2", "halo2_mcc", "Halo 2"),
    ("h2amp", "halo2amp_mcc", "Halo 2: Anniversary Multiplayer"),
    ("h3", "halo3_mcc", "Halo 3"),
    ("h3odst", "halo3odst_mcc", "Halo 3: ODST"),
    ("hreach", "haloreach_mcc", "Halo: Reach"),
    ("h4", "halo4_mcc", "Halo 4"),
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FunctionDoc {
    pub name: String,
    pub return_type: String,
    pub signature: String,
    pub description: String,
    pub network_safe: Option<String>,
    pub types: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GlobalDoc {
    pub name: String,
    pub value_type: String,
    pub signature: String,
    pub description: String,
}

#[derive(Default)]
pub struct ParsedDocs {
    pub functions: Vec<FunctionDoc>,
    pub globals: Vec<GlobalDoc>,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct ScriptExample {
    pub function_name: String,
    pub source_file: String,
    pub source_line: usize,
    pub code: String,
}

pub fn parse_document(text: &str) -> ParsedDocs {
    let mut parsed = ParsedDocs::default();
    let mut globals = false;
    let lines: Vec<&str> = text.lines().collect();
    let mut index = 0;
    while index < lines.len() {
        let trimmed = lines[index].trim();
        if trimmed.eq_ignore_ascii_case("; AVAILABLE EXTERNAL GLOBALS:") {
            globals = true;
            index += 1;
            continue;
        }
        if !trimmed.starts_with('(') || !trimmed.ends_with(')') {
            index += 1;
            continue;
        }
        let signature = trimmed.to_owned();
        let mut comments = Vec::new();
        index += 1;
        while index < lines.len() {
            let next = lines[index].trim();
            if next.starts_with('(') || next.eq_ignore_ascii_case("; AVAILABLE EXTERNAL GLOBALS:") {
                break;
            }
            if let Some(comment) = next.strip_prefix(';') {
                let comment = comment.trim();
                if !comment.is_empty() {
                    comments.push(comment.to_owned());
                }
            }
            index += 1;
        }
        let Some((value_type, name, types)) = parse_signature(&signature) else {
            continue;
        };
        let network_safe = comments.iter().find_map(|line| {
            line.strip_prefix("NETWORK SAFE:")
                .map(str::trim)
                .map(str::to_owned)
        });
        let description = comments
            .into_iter()
            .filter(|line| !line.starts_with("NETWORK SAFE:"))
            .collect::<Vec<_>>()
            .join(" ");
        if globals {
            parsed.globals.push(GlobalDoc {
                name,
                value_type,
                signature,
                description,
            });
        } else {
            parsed.functions.push(FunctionDoc {
                name,
                return_type: value_type,
                signature,
                description,
                network_safe,
                types,
            });
        }
    }
    parsed
}

fn parse_signature(signature: &str) -> Option<(String, String, Vec<String>)> {
    let inner = signature.strip_prefix('(')?.strip_suffix(')')?.trim();
    let return_end = inner.find('>')?;
    let return_type = inner
        .strip_prefix('<')?
        .get(..return_end - 1)?
        .trim()
        .to_owned();
    let rest = inner.get(return_end + 1..)?.trim_start();
    let name_end = rest
        .find(|character: char| character.is_whitespace() || character == ')')
        .unwrap_or(rest.len());
    let name = rest.get(..name_end)?.trim().to_owned();
    if name.is_empty() {
        return None;
    }
    // The return type, then the parameter types, read after the name: the
    // comparison functions are named `<` and `<=`, which would otherwise
    // open a type of their own.
    let mut types = Vec::new();
    if !return_type.is_empty() {
        types.push(return_type.clone());
    }
    let mut remaining = &rest[name_end..];
    while let Some(start) = remaining.find('<') {
        remaining = &remaining[start + 1..];
        let Some(end) = remaining.find('>') else {
            break;
        };
        let value = remaining[..end].trim();
        if !value.is_empty() {
            types.push(value.to_owned());
        }
        remaining = &remaining[end + 1..];
    }
    Some((return_type, name, types))
}

pub fn extract_examples(
    text: &str,
    source_file: &str,
    documented: &BTreeSet<String>,
) -> Vec<ScriptExample> {
    let clean = strip_comments(text);
    let offsets = line_offsets(&clean);
    let bytes = clean.as_bytes();
    let mut candidates = BTreeSet::new();
    for start in 0..bytes.len() {
        if bytes[start] != b'(' {
            continue;
        }
        if let Some(end) = matching_paren(&clean, start, MAX_EXAMPLE_LEN) {
            let code = clean[start..=end].trim();
            if code.len() <= MAX_EXAMPLE_LEN && code.lines().count() <= 12
                && let Some(name) = lisp_call_name(code)
                    && documented.contains(name)
                {
                    candidates.insert(example(name, source_file, start, code, &offsets));
                }
        }
    }
    for (name_start, paren_start, name) in c_style_calls(&clean) {
        if !documented.contains(name) || declaration_context(&clean, name_start) {
            continue;
        }
        if let Some(end) = matching_paren(&clean, paren_start, MAX_EXAMPLE_LEN) {
            let code = clean[name_start..=end].trim();
            if code.len() <= MAX_EXAMPLE_LEN && code.lines().count() <= 12 {
                candidates.insert(example(name, source_file, name_start, code, &offsets));
            }
        }
    }
    candidates.into_iter().collect()
}

fn example(name: &str, source: &str, offset: usize, code: &str, lines: &[usize]) -> ScriptExample {
    ScriptExample {
        function_name: name.to_owned(),
        source_file: source.to_owned(),
        source_line: lines.partition_point(|line| *line <= offset),
        code: code.split_whitespace().collect::<Vec<_>>().join(" "),
    }
}

fn line_offsets(text: &str) -> Vec<usize> {
    let mut offsets = vec![0];
    offsets.extend(text.match_indices('\n').map(|(index, _)| index + 1));
    offsets
}

/// The longest call kept as an example, in bytes.
const MAX_EXAMPLE_LEN: usize = 600;

/// The bracket closing the one at `start`, within `limit` bytes of it. The
/// limit keeps an unbalanced bracket from sending every later `(` to the
/// end of the file.
fn matching_paren(text: &str, start: usize, limit: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    for (relative, character) in text[start..].char_indices() {
        if relative >= limit {
            return None;
        }
        if quoted {
            if escaped {
                escaped = false;
                continue;
            }
            if character == '\\' {
                escaped = true;
            } else if character == '"' {
                quoted = false;
            }
            continue;
        }
        match character {
            '"' => quoted = true,
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(start + relative);
                }
            }
            _ => {}
        }
    }
    None
}

fn lisp_call_name(code: &str) -> Option<&str> {
    let rest = code.strip_prefix('(')?.trim_start();
    let end = rest
        .find(|c: char| c.is_whitespace() || c == '(' || c == ')')
        .unwrap_or(rest.len());
    let name = &rest[..end];
    (!name.is_empty()).then_some(name)
}

fn c_style_calls(text: &str) -> Vec<(usize, usize, &str)> {
    let bytes = text.as_bytes();
    let mut calls = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index].is_ascii_alphabetic() || bytes[index] == b'_' {
            let start = index;
            index += 1;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
            {
                index += 1;
            }
            let name = &text[start..index];
            // A C call and a Lisp form head look alike once a space is allowed
            // before the parenthesis, and these files hold both by game:
            // Campaign Evolved, Halo 2, Halo 3, ODST and Reach scripts are Lisp,
            // where `(if (= x 0))` puts a space between the head and its first
            // argument; Halo 4 and Halo 2 Anniversary scripts are C-style, and
            // write `sleep (1);` and `ai_disregard (players(), TRUE)` as often as
            // `name(`. What tells them apart is the head's own parenthesis: a Lisp
            // head is the first thing inside one, a C call never is.
            //
            // So `name(` is a call wherever it is -- which keeps the C calls
            // nested inside a Lisp form, `(if (IsMultiplayer()) ...)`, that a rule
            // keyed on the preceding `(` alone would drop -- and `name (` is a call
            // unless the name opens a form. Walking whitespace unconditionally
            // stored every Lisp head with a compound first argument as a truncated
            // "example" (606 shipped rows); refusing all whitespace dropped the
            // genuine spaced C calls (at least 115 shipped rows: the ones with a
            // comma, which no Lisp form has).
            let mut paren = index;
            while paren < bytes.len() && matches!(bytes[paren], b' ' | b'\t') {
                paren += 1;
            }
            let spaced = paren > index;
            let opens_form = text[..start].trim_end().ends_with('(');
            if paren < bytes.len() && bytes[paren] == b'(' && (!spaced || !opens_form) {
                calls.push((start, paren, name));
            }
        } else {
            index += 1;
        }
    }
    calls
}

fn declaration_context(text: &str, name_start: usize) -> bool {
    let line_start = text[..name_start].rfind('\n').map_or(0, |value| value + 1);
    let prefix = text[line_start..name_start].trim_start();
    [
        "script ",
        "global ",
        "static ",
        "stub ",
        "dormant ",
        "command_script ",
    ]
    .iter()
    .any(|keyword| prefix.starts_with(keyword))
}

fn strip_comments(text: &str) -> String {
    // One pass over the characters, without collecting the file into a
    // `Vec<char>` first. A comment's characters become spaces, one each, so
    // what follows keeps its column.
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    let mut block = false;
    while let Some(character) = chars.next() {
        let next = chars.peek().copied();
        if block {
            if character == '*' && next == Some(';') {
                chars.next();
                block = false;
                out.push_str("  ");
            } else {
                out.push(if character == '\n' { '\n' } else { ' ' });
            }
            continue;
        }
        if !quoted && character == ';' && next == Some('*') {
            chars.next();
            block = true;
            out.push_str("  ");
            continue;
        }
        if !quoted && (character == ';' || (character == '/' && next == Some('/'))) {
            out.push(' ');
            while chars.peek().is_some_and(|&following| following != '\n') {
                chars.next();
                out.push(' ');
            }
            continue;
        }
        if character == '"' {
            quoted = !quoted;
        }
        out.push(character);
    }
    out
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The one `.txt` in a game's folder: its function document. A second
/// would be read as an example file and never parsed, so it is an error.
fn game_document(files: &[PathBuf], directory: &Path) -> Result<PathBuf, String> {
    let mut documents = files
        .iter()
        .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("txt")));
    let document = documents
        .next()
        .ok_or_else(|| format!("missing global document in {}", directory.display()))?;
    if let Some(other) = documents.next() {
        return Err(format!(
            "{} holds more than one .txt document ({} and {})",
            directory.display(),
            document.display(),
            other.display()
        ));
    }
    Ok(document.clone())
}

pub fn build_database(source_root: &Path, output: &Path) -> Result<(), String> {
    write_sqlite_artifact(output, create_schema, |transaction| fill_database(source_root, transaction), "ANALYZE; VACUUM;")
}

fn fill_database(source_root: &Path, transaction: &Transaction) -> Result<(), String> {
    transaction
        .execute(
            "INSERT INTO metadata(key,value) VALUES('schema_version',?1)",
            [SCHEMA_VERSION.to_string()],
        )
        .map_err(|e| e.to_string())?;

    for (folder, game_id, title) in GAMES {
        let directory = source_root.join(folder);
        let mut files = sorted_files(&directory)?;
        let doc_path = game_document(&files, &directory)?;
        transaction
            .execute(
                "INSERT INTO games(id,title) VALUES(?1,?2)",
                params![game_id, title],
            )
            .map_err(|e| e.to_string())?;
        for path in &files {
            let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let relative = path.file_name().unwrap_or_default().to_string_lossy();
            let kind = if path == &doc_path {
                "document"
            } else {
                "example"
            };
            transaction
                .execute(
                    "INSERT INTO source_files(game_id,path,kind,sha256) VALUES(?1,?2,?3,?4)",
                    params![game_id, relative.as_ref(), kind, sha256_hex(&bytes)],
                )
                .map_err(|e| e.to_string())?;
        }
        let text = read_text_lossy(&doc_path)?;
        let docs = parse_document(&text);
        let names: BTreeSet<String> = docs.functions.iter().map(|doc| doc.name.clone()).collect();
        for (order, function) in docs.functions.iter().enumerate() {
            transaction
                .execute(
                    "INSERT INTO functions(game_id,name,return_type,signature,description,network_safe,source_order) \
                     VALUES(?1,?2,?3,?4,?5,?6,?7)",
                    params![
                        game_id,
                        function.name,
                        function.return_type,
                        function.signature,
                        function.description,
                        function.network_safe,
                        order as i64
                    ],
                )
                .map_err(|e| e.to_string())?;
            for (role_order, value_type) in function.types.iter().enumerate() {
                insert_type_usage(
                    transaction,
                    game_id,
                    value_type,
                    if role_order == 0 {
                        "return"
                    } else {
                        "parameter"
                    },
                    &function.name,
                    &function.signature,
                )?;
            }
        }
        for (order, global) in docs.globals.iter().enumerate() {
            transaction
                .execute(
                    "INSERT INTO globals(game_id,name,value_type,signature,description,source_order) \
                     VALUES(?1,?2,?3,?4,?5,?6)",
                    params![
                        game_id,
                        global.name,
                        global.value_type,
                        global.signature,
                        global.description,
                        order as i64
                    ],
                )
                .map_err(|e| e.to_string())?;
            insert_type_usage(
                transaction,
                game_id,
                &global.value_type,
                "global",
                &global.name,
                &global.signature,
            )?;
        }
        let mut examples: BTreeMap<String, Vec<ScriptExample>> = BTreeMap::new();
        files.retain(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("hsc"))
        });
        for path in files {
            let text = read_text_lossy(&path)?;
            let filename = path.file_name().unwrap_or_default().to_string_lossy();
            for example in extract_examples(&text, &filename, &names) {
                let values = examples.entry(example.function_name.clone()).or_default();
                if values.iter().all(|value| value.code != example.code) && values.len() < 3 {
                    values.push(example);
                }
            }
        }
        for values in examples.values() {
            for example in values {
                transaction
                    .execute(
                        "INSERT INTO examples(game_id,function_name,source_file,source_line,code) \
                         VALUES(?1,?2,?3,?4,?5)",
                        params![
                            game_id,
                            example.function_name,
                            example.source_file,
                            example.source_line as i64,
                            example.code
                        ],
                    )
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

fn read_text_lossy(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn sorted_files(directory: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = fs::read_dir(directory)
        .map_err(|e| format!("{}: {e}", directory.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect::<Vec<_>>();
    files.sort_by_key(|path| {
        path.file_name()
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
    });
    Ok(files)
}

fn insert_type_usage(
    connection: &Connection,
    game: &str,
    value_type: &str,
    role: &str,
    symbol: &str,
    signature: &str,
) -> Result<(), String> {
    connection
        .execute(
            "INSERT OR IGNORE INTO types(game_id,name) VALUES(?1,?2)",
            params![game, value_type],
        )
        .map_err(|e| e.to_string())?;
    connection
        .execute(
            "INSERT OR IGNORE INTO type_usages(game_id,type_name,role,symbol_name,signature) \
             VALUES(?1,?2,?3,?4,?5)",
            params![game, value_type, role, symbol, signature],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// The script documentation schema.
///
/// Not every column is read by the app. `games.title`,
/// `source_files.kind` and `source_files.sha256` are provenance: they record
/// what the database was built from, for a person inspecting it with SQL (and
/// for this crate's tests). Keep them in step with the import, but nothing in
/// Baboon depends on them.
fn create_schema(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "PRAGMA journal_mode=DELETE;
         CREATE TABLE metadata(key TEXT PRIMARY KEY,value TEXT NOT NULL);
         CREATE TABLE games(id TEXT PRIMARY KEY,title TEXT NOT NULL);
         CREATE TABLE functions(id INTEGER PRIMARY KEY,game_id TEXT NOT NULL,name TEXT NOT NULL,return_type TEXT NOT NULL,signature TEXT NOT NULL,description TEXT NOT NULL,network_safe TEXT,source_order INTEGER NOT NULL);
         CREATE INDEX functions_game_name ON functions(game_id,name COLLATE NOCASE);
         CREATE TABLE globals(id INTEGER PRIMARY KEY,game_id TEXT NOT NULL,name TEXT NOT NULL,value_type TEXT NOT NULL,signature TEXT NOT NULL,description TEXT NOT NULL,source_order INTEGER NOT NULL);
         CREATE INDEX globals_game_name ON globals(game_id,name COLLATE NOCASE);
         CREATE TABLE types(game_id TEXT NOT NULL,name TEXT NOT NULL,PRIMARY KEY(game_id,name));
         CREATE TABLE type_usages(game_id TEXT NOT NULL,type_name TEXT NOT NULL,role TEXT NOT NULL,symbol_name TEXT NOT NULL,signature TEXT NOT NULL,UNIQUE(game_id,type_name,role,symbol_name,signature));
         CREATE INDEX type_usage_lookup ON type_usages(game_id,type_name,symbol_name);
         CREATE TABLE examples(game_id TEXT NOT NULL,function_name TEXT NOT NULL,source_file TEXT NOT NULL,source_line INTEGER NOT NULL,code TEXT NOT NULL,UNIQUE(game_id,function_name,source_file,source_line,code));
         CREATE INDEX examples_lookup ON examples(game_id,function_name COLLATE NOCASE);
         CREATE TABLE source_files(game_id TEXT NOT NULL,path TEXT NOT NULL,kind TEXT NOT NULL,sha256 TEXT NOT NULL,PRIMARY KEY(game_id,path));"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_functions_overloads_metadata_and_external_globals() {
        let parsed = parse_document(
            "; AVAILABLE FUNCTIONS:\n\n\
             (<void> wake <script>)\n; wakes a script.\n; NETWORK SAFE: Yes\n\n\
             (<void> wake <script> [<boolean>])\n; alternate form.\n\n\
             ; AVAILABLE EXTERNAL GLOBALS:\n\n\
             (<boolean> debug_enabled)\n; debug toggle.\n",
        );
        assert_eq!(parsed.functions.len(), 2);
        assert_eq!(parsed.functions[0].name, "wake");
        assert_eq!(parsed.functions[0].return_type, "void");
        assert_eq!(parsed.functions[0].network_safe.as_deref(), Some("Yes"));
        assert_eq!(parsed.functions[1].types, ["void", "script", "boolean"]);
        assert_eq!(parsed.globals.len(), 1);
        assert_eq!(parsed.globals[0].name, "debug_enabled");
        assert_eq!(parsed.globals[0].value_type, "boolean");
    }

    #[test]
    fn a_game_folder_with_two_documents_is_refused() {
        let directory = Path::new("game");
        let one = [directory.join("a.txt"), directory.join("b.hsc")];
        assert_eq!(game_document(&one, directory), Ok(directory.join("a.txt")));
        let two = [directory.join("a.txt"), directory.join("b.TXT")];
        assert!(game_document(&two, directory).is_err());
    }

    #[test]
    fn a_comparison_named_with_angle_brackets_reads_only_its_real_types() {
        let (return_type, name, types) = parse_signature("(<boolean> <= <number> <number>)").unwrap();
        assert_eq!((return_type.as_str(), name.as_str()), ("boolean", "<="));
        assert_eq!(types, ["boolean", "number", "number"]);
        let (_, name, types) = parse_signature("(<boolean> < <real> <real>)").unwrap();
        assert_eq!(name, "<");
        assert_eq!(types, ["boolean", "real", "real"]);
    }

    #[test]
    fn an_unbalanced_bracket_stops_looking_at_the_example_limit() {
        let text = format!("({}", "x ".repeat(1000));
        assert_eq!(matching_paren(&text, 0, MAX_EXAMPLE_LEN), None);
        assert_eq!(matching_paren("(a (b) c)", 0, MAX_EXAMPLE_LEN), Some(8));
    }

    /// A Lisp head with a compound first argument is not a C call.
    ///
    /// The shipped database carries 606 examples of this shape — `if (=
    /// mission_start 0)`, `and (vehicle_test_seat_list v)`, `begin (vehicle_unload
    /// squad)`, all in the five Lisp-only games. Each is doubly wrong: the name is
    /// not a call at all, and the stored code was truncated at the first argument
    /// besides. The rows then occupied the three example slots a function gets, so
    /// a documented function could ship no usable example.
    #[test]
    fn a_lisp_head_is_not_read_as_a_c_call() {
        let names = |text: &str| {
            c_style_calls(text)
                .into_iter()
                .map(|(_, _, name)| name.to_owned())
                .collect::<Vec<String>>()
        };
        assert!(names(r#"(if (= mission_start 0) (print "go"))"#).is_empty());
        assert!(names(r#"(begin (vehicle_unload squad))"#).is_empty());
        assert!(names(r#"(and (vehicle_test_seat_list v) (> x 0))"#).is_empty());
    }

    /// A C call written with a space before its parenthesis is still a call --
    /// Halo 4 and Halo 2 Anniversary scripts do it all the time -- unless the name
    /// is the head of a Lisp form.
    #[test]
    fn a_c_call_with_a_space_is_still_a_call() {
        let names = |text: &str| {
            c_style_calls(text)
                .into_iter()
                .map(|(_, _, name)| name.to_owned())
                .collect::<Vec<String>>()
        };
        assert_eq!(names("sleep (1);"), ["sleep"]);
        assert_eq!(names("\tai_disregard (players() , TRUE);"), ["ai_disregard", "players"]);
        assert_eq!(names("x = f (a, b);"), ["f"]);
        // The same spelling at the head of a form is Lisp.
        assert!(names("(ai_disregard (ai_actors squad/marines) true)").is_empty());
        assert!(names("(sleep (random_range 30 60))").is_empty());
    }

    /// A real call inside a Lisp form is still found. The rule keys on the
    /// parenthesis, not on what precedes the name — which is what keeps the 743
    /// genuine Halo 4 and Halo 2 Anniversary examples that the alternative fix
    /// ("skip a name preceded by `(`") would have dropped along with the false
    /// ones, since those calls sit inside exactly such parentheses.
    #[test]
    fn a_c_call_nested_in_a_lisp_form_is_still_found() {
        let names = |text: &str| {
            c_style_calls(text)
                .into_iter()
                .map(|(_, _, name)| name.to_owned())
                .collect::<Vec<String>>()
        };
        let found = names(r#"(if (IsMultiplayer()) (print("mp")))"#);
        assert!(found.contains(&"IsMultiplayer".to_owned()), "{found:?}");
        assert!(found.contains(&"print".to_owned()), "{found:?}");
        assert!(
            !found.contains(&"if".to_owned()),
            "the Lisp head was still taken as a call: {found:?}"
        );
    }

    #[test]
    fn extracts_lisp_and_c_style_examples_and_ignores_comments() {
        let documented = ["ai_place", "thread", "print"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let text = "; (ai_place ignored)\n(script static void test\n (ai_place squad)\n)\n// thread(ignored());\nthread(run_loop());\nprint(\"hello\");\n";
        let examples = extract_examples(text, "sample.hsc", &documented);
        assert!(examples.iter().any(|example| {
            example.function_name == "ai_place" && example.code == "(ai_place squad)"
        }));
        assert!(
            examples
                .iter()
                .any(|example| example.function_name == "thread")
        );
        assert!(
            examples
                .iter()
                .any(|example| example.function_name == "print")
        );
        assert!(
            examples
                .iter()
                .all(|example| !example.code.contains("ignored"))
        );
    }

    #[test]
    fn malformed_or_oversized_calls_are_not_examples() {
        let documented = ["print"].into_iter().map(str::to_owned).collect();
        let oversized = format!("(print {})", "x ".repeat(400));
        let text = format!("(print \"unterminated\"\n{oversized}");
        assert!(extract_examples(&text, "bad.hsc", &documented).is_empty());
    }

    #[test]
    fn comments_become_spaces_and_quoted_semicolons_stay() {
        let text = "(print \"a;b\") ; note\n;* block\nstill *;(x) // c\n";
        let clean = strip_comments(text);
        assert_eq!(clean.len(), text.len());
        assert_eq!(clean, "(print \"a;b\")       \n        \n        (x)     \n");
    }

    #[test]
    fn sha256_is_stable() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn the_committed_database_has_the_schema_the_import_writes() {
        // A column dropped from (or added to) the schema must reach the
        // committed file too, by regenerating it.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/script_docs.sqlite3");
        let committed = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let fresh = Connection::open_in_memory().unwrap();
        create_schema(&fresh).unwrap();
        let tables = |connection: &Connection| -> Vec<(String, String)> {
            let mut statement = connection
                .prepare("SELECT name, sql FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
                .unwrap();
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        assert_eq!(tables(&committed), tables(&fresh));
    }

    #[test]
    fn committed_database_contains_every_game_and_valid_sources() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/script_docs.sqlite3");
        // Read-only: a read-write open would create an empty file in `docs/`.
        let connection = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let version: i64 = connection
            .query_row(
                "SELECT CAST(value AS INTEGER) FROM metadata WHERE key='schema_version'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        let game_count: i64 = connection
            .query_row("SELECT COUNT(*) FROM games", [], |row| row.get(0))
            .unwrap();
        assert_eq!(game_count, 7);
        for (_, game, _) in GAMES {
            let counts: (i64, i64, i64) = connection
                .query_row(
                    "SELECT (SELECT COUNT(*) FROM functions WHERE game_id=?1),
                        (SELECT COUNT(*) FROM globals WHERE game_id=?1),
                        (SELECT COUNT(*) FROM types WHERE game_id=?1)",
                    [game],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert!(counts.0 > 0, "{game} has no functions");
            assert!(counts.1 > 0, "{game} has no globals");
            assert!(counts.2 > 0, "{game} has no types");
        }
        let invalid_hashes: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM source_files WHERE length(sha256) != 64",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(invalid_hashes, 0);
        let orphan_examples: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM examples e WHERE NOT EXISTS(
                 SELECT 1 FROM source_files s WHERE s.game_id=e.game_id AND s.path=e.source_file AND s.kind='example')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(orphan_examples, 0);
    }
}
