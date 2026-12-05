//! What the generated artifacts' writers (the `build_script_docs` and
//! `build_tag_compat` tools in `src/bin`) and their readers in the app must
//! agree on: the schema versions and the CSV quoting.
//!
//! The tools are their own crates and cannot reach the app's module tree, so
//! they bring this file in with `#[path]`. It therefore depends on nothing
//! but `std`.

/// The `metadata.schema_version` the script documentation is written with,
/// and the only one the app reads.
pub(crate) const SCRIPT_DOCS_SCHEMA_VERSION: i64 = 1;

/// The `meta.schema_version` the tag compatibility database is written with,
/// and the only one the app reads.
pub(crate) const TAG_COMPAT_SCHEMA_VERSION: i64 = 1;

/// One CSV cell, quoted when it holds a comma, a quote or either line-break
/// character (RFC 4180), with its quotes doubled.
pub(crate) fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_owned()
    }
}

/// One CSV row: the cells quoted by [`csv_field`] and joined by commas, with
/// no line ending.
pub(crate) fn csv_row(cells: &[&str]) -> String {
    cells.iter().map(|cell| csv_field(cell)).collect::<Vec<_>>().join(",")
}
